//! The playlists, their channels and guides: where they're kept, and refreshing them in the background.

use crate::adding;
use crate::channels::Mark;
use crate::log;
use crate::settings::Category;
use phone::{Answer, Form};
use platform::device::{self, now};
use playlists::private::hide;
use std::collections::{HashMap, HashSet};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use store::file::{self, Named};
use store::guide::{self, Around, Outcome};
use store::pace::Playing;
use store::refresh::{self, Fetched, Found};
use store::{Details, Lineup, Playlist, Store};
use stream::http::{Closer, Source};

/// How old a playlist gets before it's read again.
const DAY: i64 = 24 * 60 * 60;
/// How long to leave a playlist that couldn't be read.
const TRY_AGAIN: Duration = Duration::from_secs(50);
/// An address for channels that are just a file, so there's nothing to refresh.
pub const TEST: &str = "test:";

/// Names of what's remembered: how many days of the guide to keep, and what `playlists.txt` said.
const DAYS: &str = "guide days";
const SAID: &str = "playlists file";

/// Public test streams, for when there's nothing else.
const PUBLIC: &str = "
Test pattern (Apple) = https://devstreaming-cdn.apple.com/videos/streaming/examples/img_bipbop_adv_example_ts/master.m3u8
Big Buck Bunny (Mux) = https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8
";

pub enum Update {
    Channels(Lineup),
    /// There are new programmes.
    Guide,
    /// What's being read of a playlist now, if anything is.
    Doing(i64, Option<Part>),
    /// How reading part of a playlist went: what was wrong, if anything.
    Went(i64, Part, Option<String>),
    /// One's been added from a phone, and what it's called.
    Added(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Channels,
    Guide,
}

/// How a playlist's getting on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub doing: Option<Part>,
    /// What's wrong with its channels, and with its guide.
    pub channels: Option<String>,
    pub guide: Option<String>,
}

/// Something to keep.
enum Save {
    /// By name, and its value.
    Setting(&'static str, String),
    /// Whether a channel's a favourite.
    Favourite(Mark, bool),
    /// The sound track to play a channel with.
    Sound(Mark, String),
    /// Hide some of a playlist's categories, or show them again.
    Hidden(i64, Vec<String>, bool),
    /// Tell the app of the channels there are, now that it's known which are hidden.
    Tell,
    /// Forget a playlist.
    Remove(i64),
}

pub struct Library {
    pub store: Store,
    pub file: PathBuf,
    /// The program's own folder, which files are copied to along with it.
    beside: PathBuf,
    /// Whether anything's playing, which refreshing gives way to.
    pub playing: Playing,
    updates: (Sender<Update>, Receiver<Update>),
    /// When refreshing last started. Every thread that's still at it holds `busy`, and `reading` says
    /// whether one's on the channels, which come first. Only one at a time does guides.
    tried: Option<Instant>,
    busy: Arc<Mutex<()>>,
    reading: Arc<AtomicBool>,
    /// Playlists to read whether they're due or not, and whether to look again at what's due.
    wanted: Vec<i64>,
    again: bool,
    /// How many days of the guide to keep.
    pub days: i64,
    states: HashMap<i64, State>,
    /// The categories that aren't shown, by playlist and name, however soon that's saved.
    hidden: HashSet<(i64, String)>,
    /// How many playlists there are.
    count: usize,
    /// Whether any of it went wrong last time.
    failed: Arc<AtomicBool>,
    saver: Option<(Sender<Save>, JoinHandle<()>)>,
}

/// Says channels are being read until it's over, however it ends.
struct Reading(Arc<AtomicBool>);

impl Reading {
    fn new(reading: &Arc<AtomicBool>) -> Reading {
        reading.store(true, Ordering::Relaxed);
        Reading(reading.clone())
    }
}

impl Drop for Reading {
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

/// It's as well if it was never there.
fn gone(removed: std::io::Result<()>) -> std::io::Result<()> {
    removed.or_else(|e| if e.kind() == ErrorKind::NotFound { Ok(()) } else { Err(e) })
}

/// Removes a folder, even if something's saved in it meanwhile.
fn remove_folder(folder: &Path) -> std::io::Result<()> {
    let mut removed = gone(std::fs::remove_dir_all(folder));
    for _ in 0..10 {
        if removed.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        removed = gone(std::fs::remove_dir_all(folder));
    }
    removed
}

/// Removes what the app keeps from the program's own folder, where it is if there's nowhere better.
fn remove_own(folder: &Path) -> std::io::Result<()> {
    let own = |name: &str| {
        ["tellycine.db", "logos.db", "guide-", "playlist-", "upload-"].iter().any(|start| name.starts_with(start))
    };
    for file in std::fs::read_dir(folder)? {
        let file = file?;
        if own(&file.file_name().to_string_lossy()) {
            gone(std::fs::remove_file(file.path()))?;
        }
    }
    Ok(())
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
            let mut library = Library::with(Store::in_memory(), PathBuf::from(":memory:"), Path::new(""))?;
            let added = library.add_test_channels(&test_channels(PUBLIC));
            return added.map(|()| library).map_err(|e| format!("the channels couldn't be saved: {e}"));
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
        let updates = channel();
        let (other, said) = (file.clone(), updates.0.clone());
        let saver = (saver, std::thread::spawn(move || save(&other, &saving, &said)));
        let mut library = Library {
            store,
            file,
            beside: beside.to_owned(),
            playing: Playing::default(),
            updates,
            tried: None,
            busy: Arc::default(),
            reading: Arc::default(),
            wanted: Vec::new(),
            again: false,
            days: guide::DAYS,
            states: HashMap::new(),
            hidden: HashSet::new(),
            count: 0,
            failed: Arc::default(),
            saver: Some(saver),
        };
        library.read_files(beside).map_err(|e| format!("the playlists couldn't be saved: {e}"))?;
        library.count = library.store.playlists().map_err(|e| format!("the playlists couldn't be read: {e}"))?.len();
        let hidden = library.store.hidden().map_err(|e| format!("the hidden categories couldn't be read: {e}"))?;
        library.hidden = hidden.into_iter().collect();
        let days = library.store.setting(DAYS).ok().flatten();
        library.days = days.and_then(|days| days.parse().ok()).unwrap_or(guide::DAYS);
        if let Some(folder) = library.file.parent().filter(|folder| folder.is_absolute())
            && let Err(e) = guide::tidy(&library.store, folder)
        {
            log!("old guides couldn't be cleared up: {e}");
        }
        Ok(library)
    }

    /// Adds what's in `playlists.txt`, if that's changed since last time: it's copied along with every
    /// version of the app, and mustn't undo what's been done on the TV since.
    fn read_files(&mut self, beside: &Path) -> store::Result<()> {
        // Nowhere for the public streams, so not in whatever folder this happens to be.
        let read =
            |name: &str| if beside.is_absolute() { std::fs::read_to_string(beside.join(name)).ok() } else { None };
        let text = read("playlists.txt").unwrap_or_default();
        let said = guide::fingerprint(text.as_bytes());
        if self.store.setting(SAID)?.as_ref() != Some(&said) {
            let (named, wrong) = file::read(&text);
            for line in wrong {
                log!("playlists.txt: line {line} isn't a playlist");
            }
            if !named.is_empty() {
                self.store.add_playlists(&named)?;
                self.store.set(SAID, &said)?;
                log!("playlists.txt: {} playlists added or changed", named.len());
            }
        }
        let known = self.store.playlists()?;
        let real = known.iter().any(|p| p.address != TEST);
        for test in known.iter().filter(|p| real && p.address == TEST) {
            self.store.remove(test.id)?;
        }
        let channels = read("channels.txt").map(|text| test_channels(&text));
        match channels.filter(|own| !real && !own.channels.is_empty()) {
            Some(channels) => self.add_test_channels(&channels),
            None => Ok(()),
        }
    }

    fn add_test_channels(&mut self, channels: &Fetched) -> store::Result<()> {
        let (name, address) = ("Test channels".into(), TEST.into());
        self.store.add(&Named { name, address, login: None, guides: Vec::new(), combine: false }, channels, now())?;
        Ok(())
    }

    /// Reads the playlists and guides that are due again, in the background.
    pub fn refresh(&mut self) {
        if !self.busy() && self.tried.is_none_or(|tried| tried.elapsed() >= TRY_AGAIN) {
            self.start();
        }
    }

    /// Reads a playlist and its guide again as soon as can be, along with anything that's due.
    pub fn refresh_now(&mut self, playlist: i64) {
        self.wanted.push(playlist);
    }

    /// Whether anything's being read.
    pub fn busy(&self) -> bool {
        Arc::strong_count(&self.busy) > 1
    }

    /// Changes how many days of the guide to keep. The guides are read again to suit once it's certain,
    /// with `refresh_guides`.
    pub fn set_days(&mut self, days: i64) {
        self.days = days;
        self.remember(DAYS, days.to_string());
    }

    pub fn refresh_guides(&mut self) {
        self.again = true;
    }

    fn start(&mut self) {
        (self.tried, self.again) = (Some(Instant::now()), false);
        let days = self.days;
        let wanted = std::mem::take(&mut self.wanted);
        let playlists: Vec<Playlist> = match self.store.playlists() {
            Ok(all) => all.into_iter().filter(|p| p.address != TEST).collect(),
            Err(e) => return log!("the playlists couldn't be read: {e}"),
        };
        if playlists.is_empty() {
            return;
        }
        let (file, updates, playing) = (self.file.clone(), self.updates.0.clone(), self.playing.clone());
        let (busy, reading, failed) = (self.busy.clone(), Reading::new(&self.reading), self.failed.clone());
        std::thread::spawn(move || {
            device::give_way();
            let mut wrong = false;
            let old = |p: &&Playlist| p.refreshed.is_none_or(|then| !(0..DAY).contains(&(now() - then)));
            for playlist in playlists.iter().filter(|p| old(p) || wanted.contains(&p.id)) {
                let _ = updates.send(Update::Doing(playlist.id, Some(Part::Channels)));
                let went = match refresh_one(playlist, &file, &updates) {
                    Ok(()) => None,
                    Err(why) => {
                        wrong = true;
                        let why = hide(&why, &playlist.secrets());
                        log!("playlist {}: FAILED {why}", playlist.id);
                        Some(why)
                    }
                };
                let _ = updates.send(Update::Went(playlist.id, Part::Channels, went));
                let _ = updates.send(Update::Doing(playlist.id, None));
            }
            drop(reading);
            let _one = busy.lock().unwrap_or_else(|e| e.into_inner());
            wrong |= !refresh_guides(&file, &Guides { playing: &playing, wanted: &wanted, days, updates: &updates });
            failed.store(wrong, Ordering::Relaxed);
        });
    }

    /// What to do with a form that a phone sent, on whichever thread it comes on.
    pub fn adder(&self) -> impl Fn(Form) -> Answer + Send + Sync + 'static {
        let (file, updates) = (self.file.clone(), self.updates.0.clone());
        move |form| {
            device::give_way();
            let added =
                adding::add(&form, &file, now()).inspect_err(|why| log!("nothing added from a phone: {why}"))?;
            // Not its name: that can be the server's, and the log is for others to read.
            log!("playlist {}: added from a phone, with {} channels", added.id, added.channels);
            let told = Store::open(&file).and_then(|store| tell_channels(&store, &updates));
            let _ = told.inspect_err(|e| log!("the channels couldn't be read: {e}"));
            let _ = updates.send(Update::Added(added.name.clone()));
            Ok(format!("{} is on your TV now, with {} channels.", added.name, crowd(added.channels)))
        }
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

    pub fn set_sound(&self, channel: Mark, sound: String) {
        self.save(Save::Sound(channel, sound));
    }

    /// A playlist's categories, in its provider's order.
    pub fn categories(&self, playlist: i64) -> Vec<Category> {
        let all = self.store.categories(playlist).unwrap_or_else(|e| {
            log!("the categories couldn't be read: {e}");
            Vec::new()
        });
        let one = |(name, channels): (String, usize)| {
            let key = (playlist, name);
            Category { shown: !self.hidden.contains(&key), name: key.1, channels }
        };
        all.into_iter().map(one).collect()
    }

    /// Hides some of a playlist's categories, or shows them again. `tell` follows once they've all been
    /// chosen, as reading thousands of channels again for each would take a while.
    pub fn set_hidden(&mut self, playlist: i64, names: Vec<String>, on: bool) {
        for name in &names {
            let key = (playlist, name.clone());
            if on {
                self.hidden.insert(key)
            } else {
                self.hidden.remove(&key)
            };
        }
        self.save(Save::Hidden(playlist, names, on));
    }

    /// Has the channels read again, to suit which categories are hidden now.
    pub fn tell(&self) {
        self.save(Save::Tell);
    }

    /// Forgets a playlist, its channels and everything that goes with them. New channels follow.
    pub fn remove(&self, playlist: i64) {
        self.save(Save::Remove(playlist));
    }

    /// Removes everything the app has kept on the TV. The app has to close straight after: anything
    /// that's still being read finds nowhere to save it, and is stopped by that.
    pub fn erase(self) -> std::io::Result<()> {
        let (file, beside) = (self.file.clone(), self.beside.clone());
        // Closes the database, once what's still to be saved has been.
        drop(self);
        let Some(folder) = file.parent().filter(|folder| folder.is_absolute()) else { return Ok(()) };
        // These hold logins too, and would add their playlists again.
        let copied = ["playlists.txt", "channels.txt"].map(|name| gone(std::fs::remove_file(beside.join(name))));
        let kept = if folder == beside { remove_own(folder) } else { remove_folder(folder) };
        copied.into_iter().chain([kept]).collect()
    }

    pub fn has_playlists(&self) -> bool {
        self.count > 0
    }

    /// The playlists, and how each is getting on.
    pub fn details(&self) -> Vec<(Details, State)> {
        let all = self.store.details().unwrap_or_else(|e| {
            log!("the playlists couldn't be read: {e}");
            Vec::new()
        });
        all.into_iter().map(|p| (self.states.get(&p.id).cloned().unwrap_or_default(), p)).map(|(s, p)| (p, s)).collect()
    }

    /// Why there are no channels, if that's why.
    pub fn trouble(&self) -> Option<&str> {
        self.states.values().find_map(|state| state.channels.as_deref())
    }

    fn save(&self, what: Save) {
        if let Some((saver, _)) = &self.saver {
            let _ = saver.send(what);
        }
    }

    /// What refreshing has brought since last time.
    pub fn update(&mut self) -> Option<Update> {
        let wanted = !self.wanted.is_empty() && !self.reading.load(Ordering::Relaxed);
        if wanted || (self.again && !self.busy()) {
            self.start();
        }
        let update = self.updates.1.try_recv().ok()?;
        match &update {
            Update::Channels(lineup) => {
                self.count = lineup.playlists.len();
                self.states.retain(|id, _| lineup.playlists.iter().any(|(own, _)| own == id));
            }
            Update::Doing(playlist, part) => self.states.entry(*playlist).or_default().doing = *part,
            Update::Went(playlist, part, wrong) => {
                let state = self.states.entry(*playlist).or_default();
                let part = if *part == Part::Channels { &mut state.channels } else { &mut state.guide };
                part.clone_from(wrong);
            }
            _ => {}
        }
        Some(update)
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

/// A number with commas in it, as "5,853".
pub fn crowd(number: usize) -> String {
    let digits = number.to_string();
    let start = digits.len() % 3;
    let (first, rest) = digits.split_at(start);
    let threes = rest.as_bytes().chunks(3).map(|three| String::from_utf8_lossy(three));
    let parts: Vec<_> = (!first.is_empty()).then(|| first.into()).into_iter().chain(threes).collect();
    parts.join(",")
}

fn save(file: &Path, all: &Receiver<Save>, updates: &Sender<Update>) {
    let mut store = None;
    for what in all {
        let keep = |store: &mut Store| match &what {
            Save::Setting(name, value) => store.set(name, value),
            Save::Favourite(channel, on) => store.set_favourite(channel.playlist, &channel.id, &channel.name, *on),
            Save::Sound(channel, sound) => store.set_sound(channel.playlist, &channel.id, sound),
            Save::Hidden(playlist, names, on) => store.set_hidden(*playlist, names, *on),
            Save::Tell => tell_channels(store, updates),
            Save::Remove(playlist) => {
                store.remove(*playlist)?;
                log!("playlist {playlist} removed");
                tell_channels(store, updates)
            }
        };
        let saved = match &mut store {
            Some(store) => keep(store),
            None => Store::open(file).and_then(|new| keep(store.insert(new))),
        };
        if let Err(e) = saved {
            let name = match what {
                Save::Setting(name, _) => name,
                Save::Favourite(..) => "a favourite",
                Save::Sound(..) => "a sound track",
                Save::Hidden(..) | Save::Tell => "which categories are hidden",
                Save::Remove(_) => "removing a playlist",
            };
            log!("{name} wasn't saved: {e}");
        }
    }
}

/// How to refresh the guides.
struct Guides<'a> {
    playing: &'a Playing,
    /// The playlists whose guides are looked at even if they aren't due.
    wanted: &'a [i64],
    days: i64,
    updates: &'a Sender<Update>,
}

/// Refreshes the guides that are due. False if any couldn't be.
fn refresh_guides(file: &Path, how: &Guides) -> bool {
    let Guides { playing, wanted, days, updates } = *how;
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
        let anyway = wanted.contains(&playlist.id);
        let around = Around { folder, playing, now: now(), days, anyway, changed: &changed };
        let hidden = |why: &str| hide(why, &playlist.secrets());
        let went = |wrong| {
            let _ = updates.send(Update::Went(playlist.id, Part::Guide, wrong));
        };
        let _ = updates.send(Update::Doing(playlist.id, Some(Part::Guide)));
        match guide::refresh(&mut store, playlist, &around) {
            Ok(Outcome::NotDue) => {}
            Ok(Outcome::Unchanged) => {
                log!("guide for playlist {}: the same as last time", playlist.id);
                went(None);
            }
            Ok(Outcome::Imported(s)) => {
                log!(
                    "guide for playlist {}: {} of {} programmes for {} of {} channels, {:.1} MB downloaded in {:.1} s and imported in {:.1} s, {:?} MB used",
                    playlist.id,
                    s.kept,
                    s.read,
                    s.with,
                    s.channels,
                    s.size as f64 / 1e6,
                    s.download.as_secs_f64(),
                    s.import.as_secs_f64(),
                    device::memory_used()
                );
                let trouble = s.trouble.map(|trouble| hidden(&trouble));
                if let Some(trouble) = &trouble {
                    log!("guide for playlist {}: {trouble}", playlist.id);
                }
                went(trouble);
            }
            Err(why) => {
                let why = hidden(&why);
                log!("guide for playlist {}: FAILED {why}", playlist.id);
                went(Some(why));
                fine = false;
            }
        }
        let _ = updates.send(Update::Doing(playlist.id, None));
    }
    fine
}

/// Tells the app of the channels as they are now. Several threads do this, so they take turns: the last
/// to tell is always the last to have read them.
fn tell_channels(store: &Store, updates: &Sender<Update>) -> store::Result<()> {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let _ = updates.send(Update::Channels(store.lineup()?));
    Ok(())
}

fn refresh_one(playlist: &Playlist, file: &Path, updates: &Sender<Update>) -> Result<(), String> {
    let started = Instant::now();
    let new = refresh::fetch(playlist, &Closer::default())?;
    let read = started.elapsed().as_millis();
    let save = || {
        let mut store = Store::open(file)?;
        store.refreshed(playlist.id, &new, now())?;
        tell_channels(&store, updates)
    };
    save().map_err(|e| format!("it couldn't be saved: {e}"))?;
    log!(
        "playlist {}: {} channels in {} categories, read in {read} ms and saved in {} ms",
        playlist.id,
        new.channels.len(),
        new.categories.len(),
        started.elapsed().as_millis() - read
    );
    Ok(())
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
    fn numbers_have_commas() {
        assert_eq!([0, 999, 1000, 5853, 1_234_567].map(crowd), ["0", "999", "1,000", "5,853", "1,234,567"]);
    }

    #[test]
    fn a_playlists_file_counts_only_when_it_changes() {
        let folder = std::env::temp_dir().join(format!("tellycine-library-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let open = || Library::with(Store::open(&folder.join("test.db")), folder.join("test.db"), &folder).unwrap();
        let names = |library: &Library| -> Vec<String> { library.details().into_iter().map(|(p, _)| p.name).collect() };
        let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
        // Channels to test with are only there while there's nothing else.
        write("channels.txt", "One = http://h/1.ts");
        assert_eq!(names(&open()), ["Test channels"]);
        write("playlists.txt", "A = http://a\nB = http://b");
        let mut library = open();
        assert_eq!(names(&library), ["A", "B"]);
        let first = library.details()[0].0.id;
        library.store.remove(first).unwrap();
        drop(library);
        assert_eq!(names(&open()), ["B"]);
        write("playlists.txt", "C = http://c");
        assert_eq!(names(&open()), ["C", "B"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn everything_can_be_removed() {
        let folder = std::env::temp_dir().join(format!("tellycine-erase-{}", std::process::id()));
        let (beside, own) = (folder.join("program"), folder.join("kept"));
        // Kept in a folder of its own, and beside the program.
        for data in [&own, &beside] {
            [&beside, &own].iter().for_each(|folder| std::fs::create_dir_all(folder).unwrap());
            for (folder, name) in
                [(&beside, "tellycine"), (&beside, "icon.png"), (data, "guide-1.db"), (data, "playlist-5.m3u")]
            {
                std::fs::write(folder.join(name), "x").unwrap();
            }
            std::fs::write(beside.join("playlists.txt"), "A = http://a").unwrap();
            let file = data.join("tellycine.db");
            let open = || Library::with(Store::open(&file), file.clone(), &beside).unwrap();
            let library = open();
            assert_eq!(library.details().len(), 1);
            library.remember(DAYS, "7".into());
            library.erase().unwrap();
            let mut left: Vec<_> = std::fs::read_dir(&beside).unwrap().map(|f| f.unwrap().file_name()).collect();
            left.sort();
            assert_eq!(left, ["icon.png", "tellycine"]);
            assert_eq!(own.exists(), *data == beside);
            // Something that was still being read has nowhere to go.
            assert!(*data == beside || Store::open(&file).is_err());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_public_streams_are_kept_apart() {
        let library = Library::open(true).unwrap();
        assert_eq!(library.store.lineup().unwrap().channels.len(), 2);
    }
}
