//! The playlists, their channels and guides: where they're kept, and refreshing them in the background.

use crate::channels::Mark;
use crate::log;
use platform::device::{self, now};
use playlists::private::hide;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use store::file::{self, Named};
use store::guide::{self, Around, Outcome};
use store::pace::Playing;
use store::refresh::{self, Fetched, Found};
use store::{Lineup, Playlist, Store};
use stream::http::{Closer, Source};

/// How old a playlist gets before it's read again.
const DAY: i64 = 24 * 60 * 60;
/// How long to leave a playlist that couldn't be read.
const TRY_AGAIN: Duration = Duration::from_secs(50);
/// An address for channels that are just a file, so there's nothing to refresh.
const TEST: &str = "test:";

/// Public test streams, for when there's nothing else.
const PUBLIC: &str = "
Test pattern (Apple) = https://devstreaming-cdn.apple.com/videos/streaming/examples/img_bipbop_adv_example_ts/master.m3u8
Big Buck Bunny (Mux) = https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8
";

pub enum Update {
    Channels(Lineup),
    /// There are new programmes.
    Guide,
    /// A playlist couldn't be read, and why.
    Failed(String),
}

/// Something to keep.
enum Save {
    /// By name, and its value.
    Setting(&'static str, String),
    /// Whether a channel's a favourite.
    Favourite(Mark, bool),
}

pub struct Library {
    pub store: Store,
    pub file: PathBuf,
    /// Whether anything's playing, which refreshing gives way to.
    pub playing: Playing,
    updates: (Sender<Update>, Receiver<Update>),
    /// When refreshing last started, and whether it's still going.
    tried: Option<Instant>,
    busy: Arc<AtomicBool>,
    /// Whether any of it went wrong last time.
    failed: Arc<AtomicBool>,
    saver: Option<(Sender<Save>, JoinHandle<()>)>,
}

/// Says a refresh is going on until it's over, however it ends.
struct Busy(Arc<AtomicBool>);

impl Busy {
    fn new(busy: &Arc<AtomicBool>) -> Busy {
        busy.store(true, Ordering::Relaxed);
        Busy(busy.clone())
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// A folder that's still there after an update, which replaces the app's own. Only the app can look
/// inside, as playlists hold logins.
fn folder(beside: &Path) -> PathBuf {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let folder = Path::new("/media/developer/app.tellycine.webos");
    let _ = std::fs::DirBuilder::new().mode(0o700).create(folder);
    // Fails if it's someone else's.
    match std::fs::set_permissions(folder, PermissionsExt::from_mode(0o700)) {
        Ok(()) => folder.into(),
        Err(_) => beside.into(),
    }
}

/// Channels from a file with one `name = address` a line.
fn test_channels(text: &str) -> Fetched {
    let (named, _) = file::read(text);
    let channels = named.into_iter().filter(|c| c.login.is_none()).map(|c| Found {
        id: c.name.clone(),
        name: c.name,
        category: Some(0),
        source: Source::new(c.address),
        ..Found::default()
    });
    Fetched { channels: channels.collect(), categories: vec!["Test channels".into()], ..Fetched::default() }
}

impl Library {
    /// Opens the database, with the playlists in the files beside the program. With `public`, there are
    /// just the public test streams, and nothing's kept.
    pub fn open(public: bool) -> Result<Library, String> {
        if public {
            return Library::with(Store::in_memory(), PathBuf::from(":memory:"), Path::new(""));
        }
        let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_owned())).unwrap_or_default();
        let file = folder(&beside).join("tellycine.db");
        let kept = file.parent() != Some(&beside);
        log!("playlists are kept {}", if kept { "through updates" } else { "until the next update" });
        Library::with(Store::open(&file), file, &beside)
    }

    fn with(store: store::Result<Store>, file: PathBuf, beside: &Path) -> Result<Library, String> {
        let store = store.map_err(|e| format!("the playlists couldn't be opened: {e}"))?;
        let (saver, saving) = channel();
        let other = file.clone();
        let saver = (saver, std::thread::spawn(move || save(&other, &saving)));
        let mut library = Library {
            store,
            file,
            playing: Playing::default(),
            updates: channel(),
            tried: None,
            busy: Arc::default(),
            failed: Arc::default(),
            saver: Some(saver),
        };
        library.read_files(beside).map_err(|e| format!("the playlists couldn't be saved: {e}"))?;
        if let Some(folder) = library.file.parent().filter(|folder| folder.is_absolute())
            && let Err(e) = guide::tidy(&library.store, folder)
        {
            log!("old guides couldn't be cleared up: {e}");
        }
        Ok(library)
    }

    fn read_files(&mut self, beside: &Path) -> store::Result<()> {
        // Nowhere for the public streams, so not in whatever folder this happens to be.
        let read =
            |name: &str| if beside.is_absolute() { std::fs::read_to_string(beside.join(name)).ok() } else { None };
        let text = read("playlists.txt").unwrap_or_default();
        let (named, wrong) = file::read(&text);
        for line in wrong {
            log!("playlists.txt: line {line} isn't a playlist");
        }
        if !named.is_empty() {
            return self.store.set_playlists(&named);
        }
        let known = self.store.playlists()?;
        if known.iter().any(|p| p.address != TEST) {
            return Ok(());
        }
        let own = read("channels.txt").map(|text| test_channels(&text));
        let channels = own.filter(|own| !own.channels.is_empty()).unwrap_or_else(|| test_channels(PUBLIC));
        self.store.set_playlists(&[Named {
            name: "Test channels".into(),
            address: TEST.into(),
            login: None,
            guides: Vec::new(),
        }])?;
        for playlist in self.store.playlists()? {
            self.store.refreshed(playlist.id, &channels, now())?;
        }
        Ok(())
    }

    /// Reads the playlists and guides that are due again, in the background.
    pub fn refresh(&mut self) {
        if self.busy.load(Ordering::Relaxed) || self.tried.is_some_and(|tried| tried.elapsed() < TRY_AGAIN) {
            return;
        }
        self.tried = Some(Instant::now());
        let playlists: Vec<Playlist> = match self.store.playlists() {
            Ok(all) => all.into_iter().filter(|p| p.address != TEST).collect(),
            Err(e) => return log!("the playlists couldn't be read: {e}"),
        };
        if playlists.is_empty() {
            return;
        }
        let (file, updates, playing) = (self.file.clone(), self.updates.0.clone(), self.playing.clone());
        let (busy, failed) = (Busy::new(&self.busy), self.failed.clone());
        std::thread::spawn(move || {
            let _busy = busy;
            device::give_way();
            let mut wrong = false;
            let old = |p: &&Playlist| p.refreshed.is_none_or(|then| !(0..DAY).contains(&(now() - then)));
            for playlist in playlists.iter().filter(old) {
                let update = match refresh_one(playlist, &file) {
                    Ok(lineup) => Update::Channels(lineup),
                    Err(why) => {
                        wrong = true;
                        let why = hide(&why, &playlist.secrets());
                        log!("playlist {}: FAILED {why}", playlist.name);
                        Update::Failed(format!("{}: {why}", playlist.name))
                    }
                };
                let _ = updates.send(update);
            }
            wrong |= !refresh_guides(&file, &playing, &updates);
            failed.store(wrong, Ordering::Relaxed);
        });
    }

    /// Whether something couldn't be refreshed, so it's worth trying again soon.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Keeps something for next time. It's written on another thread, as a refresh can hold the
    /// database for a while.
    pub fn remember(&self, name: &'static str, value: String) {
        self.save(Save::Setting(name, value));
    }

    pub fn set_favourite(&self, channel: Mark, on: bool) {
        self.save(Save::Favourite(channel, on));
    }

    fn save(&self, what: Save) {
        if let Some((saver, _)) = &self.saver {
            let _ = saver.send(what);
        }
    }

    /// What refreshing has brought since last time.
    pub fn update(&self) -> Option<Update> {
        self.updates.1.try_recv().ok()
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        if let Some((saver, thread)) = self.saver.take() {
            drop(saver);
            let _ = thread.join();
        }
    }
}

fn save(file: &Path, all: &Receiver<Save>) {
    let mut store = None;
    for what in all {
        let keep = |store: &Store| match &what {
            Save::Setting(name, value) => store.set(name, value),
            Save::Favourite(channel, on) => store.set_favourite(channel.playlist, &channel.id, &channel.name, *on),
        };
        let saved = match &store {
            Some(store) => keep(store),
            None => Store::open(file).and_then(|new| keep(store.insert(new))),
        };
        if let Err(e) = saved {
            let name = if let Save::Setting(name, _) = what { name } else { "a favourite" };
            log!("{name} wasn't saved: {e}");
        }
    }
}

/// Refreshes the guides that are due. False if any couldn't be.
fn refresh_guides(file: &Path, playing: &Playing, updates: &Sender<Update>) -> bool {
    let opened = Store::open(file).and_then(|store| Ok((store.playlists()?, store)));
    let (playlists, mut store) = match opened {
        Ok(opened) => opened,
        Err(e) => {
            log!("the guides couldn't be opened: {e}");
            return false;
        }
    };
    let mut fine = true;
    let changed = || {
        let _ = updates.send(Update::Guide);
    };
    for playlist in playlists.iter().filter(|p| p.address != TEST) {
        let folder = file.parent().unwrap_or(Path::new(""));
        let around = Around { folder, playing, now: now(), changed: &changed };
        let hidden = |why: &str| hide(why, &playlist.secrets());
        match guide::refresh(&mut store, playlist, &around) {
            Ok(Outcome::NotDue) => {}
            Ok(Outcome::Unchanged) => log!("guide for {}: the same as last time", playlist.name),
            Ok(Outcome::Imported(s)) => {
                log!(
                    "guide for {}: {} of {} programmes for {} of {} channels, {:.1} MB downloaded in {:.1} s and imported in {:.1} s, {:?} MB used",
                    playlist.name,
                    s.kept,
                    s.read,
                    s.with,
                    s.channels,
                    s.size as f64 / 1e6,
                    s.download.as_secs_f64(),
                    s.import.as_secs_f64(),
                    device::memory_used()
                );
                if let Some(trouble) = s.trouble {
                    log!("guide for {}: {}", playlist.name, hidden(&trouble));
                }
            }
            Err(why) => {
                log!("guide for {}: FAILED {}", playlist.name, hidden(&why));
                fine = false;
            }
        }
    }
    fine
}

fn refresh_one(playlist: &Playlist, file: &Path) -> Result<Lineup, String> {
    let started = Instant::now();
    let new = refresh::fetch(playlist, &Closer::default())?;
    let read = started.elapsed().as_millis();
    let save = || {
        let mut store = Store::open(file)?;
        store.refreshed(playlist.id, &new, now())?;
        store.lineup()
    };
    let lineup = save().map_err(|e| format!("it couldn't be saved: {e}"))?;
    log!(
        "playlist {}: {} channels in {} categories, read in {read} ms and saved in {} ms",
        playlist.name,
        new.channels.len(),
        new.categories.len(),
        started.elapsed().as_millis() - read
    );
    Ok(lineup)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_from_notepad_gives_test_channels() {
        let found = test_channels(
            "\u{feff}# notes = ignored\r\n\r\nOne HD = http://tv.example/live/a/b/1.ts?x=1\r\nno address\r\n = http://x\r\nhttp://tv.example/a/b/1.ts?u = http://x\r\n",
        );
        assert_eq!(found.channels.len(), 1);
        assert_eq!(found.channels[0].name, "One HD");
        assert_eq!(found.channels[0].source.address, "http://tv.example/live/a/b/1.ts?x=1");
    }

    #[test]
    fn the_public_streams_are_kept_apart() {
        let library = Library::open(true).unwrap();
        assert_eq!(library.store.lineup().unwrap().channels.len(), 2);
    }
}
