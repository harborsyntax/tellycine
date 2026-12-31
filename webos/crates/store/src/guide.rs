//! Guides: refreshing them, and reading a channel's programmes.
//!
//! A playlist's programmes are in a file of their own beside the main database. A new guide goes into
//! a new file, so importing one never gets in the way of reading the old one or of anything else, and
//! swapping it in is a matter of noting its name. The old file is then deleted.

use crate::pace::{Pacer, Playing, Throttle};
use crate::refresh::{PATIENCE, SAVED, unzipped};
use crate::{Playlist, Result, Store};
use playlists::matcher::Matcher;
pub use playlists::xmltv::Programme;
use playlists::xmltv::{self, Guide};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use stream::http::{self, Closer, Source, Version};

/// Goes up when importing changes, so that guides are imported again. 2: those compressed with XZ.
const IMPORT: u32 = 2;
const HOUR: i64 = 60 * 60;
/// How many days ahead programmes are kept, unless it's been changed.
pub const DAYS: i64 = 3;
/// How long they're kept after they've ended.
const PAST: i64 = 6 * HOUR;
/// How old a guide gets before it's looked at again.
const OLD: i64 = 12 * HOUR;
/// Programmes at a time, between rests.
const BATCH: usize = 1000;
/// The longest description kept, in bytes.
const DESCRIPTION: usize = 1000;
/// How often the first guide is shown as it fills up.
const SHOW: Duration = Duration::from_secs(3);

/// What a refresh needs besides the playlist.
pub struct Around<'a> {
    /// Where guides are kept.
    pub folder: &'a Path,
    pub playing: &'a Playing,
    /// In seconds since 1970.
    pub now: i64,
    /// How many days ahead to keep.
    pub days: i64,
    /// Look at it even if it isn't time to.
    pub anyway: bool,
    /// Called when there are new programmes to read.
    pub changed: &'a dyn Fn(),
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// There's no guide to refresh, or it isn't time to.
    NotDue,
    /// It's the same as last time.
    Unchanged,
    Imported(Summary),
}

#[derive(Debug, Default, PartialEq)]
pub struct Summary {
    /// Downloaded, in bytes, and how long that and the rest took.
    pub size: u64,
    pub download: Duration,
    pub import: Duration,
    /// How many programmes the guide had, and how many were kept.
    pub read: usize,
    pub kept: usize,
    /// How many of the playlist's channels, by guide id, have any, and how many there are.
    pub with: usize,
    pub channels: usize,
    /// What went wrong, if there's a guide in spite of it.
    pub trouble: Option<String>,
}

/// What's known of a playlist's guide.
#[derive(Default)]
struct Known {
    file: Option<String>,
    inputs: Option<String>,
    trimmed: bool,
    checked: Option<i64>,
    sources: HashMap<String, (Version, String)>,
}

/// A guide that's been downloaded.
struct Got {
    part: Part,
    version: Version,
    hash: String,
}

/// A file that's deleted when it's done with.
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// FNV-1a, which is plenty to tell whether something has changed.
struct Hash(u64);

impl Hash {
    fn new() -> Hash {
        Hash(0xCBF2_9CE4_8422_2325)
    }

    fn add(&mut self, bytes: &[u8]) {
        self.0 = bytes.iter().fold(self.0, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3));
    }

    fn text(&self) -> String {
        format!("{:016x}", self.0)
    }
}

/// Something short that changes with what it's of.
pub fn fingerprint(bytes: &[u8]) -> String {
    let mut hash = Hash::new();
    hash.add(bytes);
    hash.text()
}

/// What a guide depends on besides the guide itself. It's imported again when this changes.
fn inputs(guides: &[String], wanted: &[String], days: i64) -> String {
    let mut hash = Hash::new();
    hash.add(format!("{IMPORT} {days}\n").as_bytes());
    for part in guides.iter().chain(wanted) {
        hash.add(part.as_bytes());
        hash.add(b"\n");
    }
    hash.text()
}

/// Refreshes a playlist's guide, if it's due. It isn't imported again if it hasn't changed since last
/// time: the server's asked, and what it sends is compared.
pub fn refresh(store: &mut Store, playlist: &Playlist, around: &Around) -> std::result::Result<Outcome, String> {
    let saving = |e: rusqlite::Error| format!("the guide couldn't be saved: {e}");
    let wanted = store.guide_ids(playlist.id).map_err(saving)?;
    if playlist.guides.is_empty() || wanted.is_empty() {
        return Ok(Outcome::NotDue);
    }
    let known = store.known_guide(playlist.id).map_err(saving)?;
    let inputs = inputs(&playlist.guides, &wanted, around.days);
    let same = known.inputs.as_ref() == Some(&inputs)
        && known.file.as_ref().is_some_and(|file| around.folder.join(file).exists());
    if same && !around.anyway && known.checked.is_some_and(|then| (0..OLD).contains(&(around.now - then))) {
        return Ok(Outcome::NotDue);
    }

    let started = Instant::now();
    let could_be_same = same && !known.trimmed && playlist.guides.iter().all(|g| known.sources.contains_key(g));
    let mut throttle = Throttle::new(around.playing);
    let mut failure = None;
    let mut fetch = |i: usize, address: &str, had: &Version| {
        let part = Part(around.folder.join(format!("guide-{}-{i}.part", playlist.id)));
        download(address, part, had, &mut throttle).map_err(|why| failure = Some(why)).ok()
    };
    // Each one, `Some(None)` if the server says it's the same, or `None` if it couldn't be read.
    let mut got: Vec<Option<Option<Got>>> = Vec::new();
    for (i, address) in playlist.guides.iter().enumerate() {
        let had = known.sources.get(address).filter(|_| could_be_same).map(|(version, _)| version.clone());
        got.push(fetch(i, address, &had.unwrap_or_default()));
    }
    let is_same = |(address, got): (&String, &Option<Option<Got>>)| match got {
        Some(None) => true,
        Some(Some(got)) => got.hash == known.sources[address].1,
        None => false,
    };
    if could_be_same && playlist.guides.iter().zip(&got).all(is_same) {
        store.guide_checked(playlist.id, around.now).map_err(saving)?;
        return Ok(Outcome::Unchanged);
    }
    // Others have changed, so those that haven't are needed after all.
    for (i, address) in playlist.guides.iter().enumerate() {
        if matches!(got[i], Some(None)) {
            got[i] = fetch(i, address, &Version::default());
        }
    }
    let got: Vec<(&String, Got)> =
        playlist.guides.iter().zip(got).filter_map(|(address, got)| Some((address, got??))).collect();
    if got.is_empty() {
        return Err(failure.unwrap_or_default());
    }
    let size = got.iter().filter_map(|(_, got)| Some(fs::metadata(&got.part.0).ok()?.len())).sum();
    let download = started.elapsed();

    let name = format!("guide-{}-{}.db", playlist.id, around.now);
    // Deleted again if this fails.
    let mut file = Some(Part(around.folder.join(&name)));
    // With nothing to show yet, it's shown as it fills up.
    let first = known.file.is_none();
    if first {
        store.use_guide(playlist.id, &name).map_err(saving)?;
    }
    let show = || {
        if first {
            (around.changed)();
        }
    };
    let imported = import(&around.folder.join(&name), &got, &wanted, around, &show);
    let (mut summary, trimmed) = match imported {
        Ok(done) => done,
        Err(why) => {
            if first {
                store.forget_guide(playlist.id).map_err(saving)?;
            }
            return Err(why);
        }
    };
    store.guide_imported(playlist.id, &name, &inputs, trimmed, around.now, &got).map_err(saving)?;
    if let Some(file) = file.take() {
        std::mem::forget(file);
    }
    if let Some(old) = known.file.filter(|old| *old != name) {
        let _ = fs::remove_file(around.folder.join(old));
    }
    (around.changed)();
    summary.trouble = summary.trouble.or(failure);
    Ok(Outcome::Imported(Summary { size, download, import: started.elapsed() - download, ..summary }))
}

/// Saves a guide as it was sent, zipped or not. `None` if it's still the version given.
fn download(
    address: &str,
    part: Part,
    had: &Version,
    throttle: &mut Throttle,
) -> std::result::Result<Option<Got>, String> {
    let source = Source { patience: Some(PATIENCE), ..Source::new(address) };
    let Some(mut from) = http::open_file(&source, &Closer::default(), had)? else { return Ok(None) };
    let saving = |e: std::io::Error| format!("the guide couldn't be saved: {}", e.kind());
    let mut to = File::create(&part.0).map_err(saving)?;
    let mut hash = Hash::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let count = from.read(&mut buffer)?;
        if count == 0 {
            return Ok(Some(Got { part, version: from.version, hash: hash.text() }));
        }
        hash.add(&buffer[..count]);
        to.write_all(&buffer[..count]).map_err(saving)?;
        throttle.took(count);
    }
}

/// Puts programmes into a new file.
struct Import<'a> {
    db: Connection,
    matcher: Matcher,
    pacer: Pacer,
    from: i64,
    to: i64,
    /// Some programmes were too far ahead to keep.
    trimmed: bool,
    read: usize,
    kept: usize,
    /// Programmes since the last commit.
    waiting: usize,
    with: Vec<bool>,
    failure: Option<rusqlite::Error>,
    shown: Instant,
    show: &'a dyn Fn(),
}

fn import(
    file: &Path,
    got: &[(&String, Got)],
    wanted: &[String],
    around: &Around,
    show: &dyn Fn(),
) -> std::result::Result<(Summary, bool), String> {
    let saving = |e: rusqlite::Error| format!("the guide couldn't be saved: {e}");
    let _ = fs::remove_file(file);
    let mut import = Import {
        db: new_file(file, wanted).map_err(saving)?,
        matcher: Matcher::new(wanted),
        pacer: Pacer::new(around.playing),
        from: around.now - PAST,
        to: around.now + around.days * 24 * HOUR,
        trimmed: false,
        read: 0,
        kept: 0,
        waiting: 0,
        with: vec![false; wanted.len()],
        failure: None,
        shown: Instant::now(),
        show,
    };
    let mut trouble = None;
    for (_, got) in got {
        let input = File::open(&got.part.0).and_then(unzipped).map_err(|e| e.to_string());
        // What was read before a mistake is kept.
        if let Err(why) = input.and_then(|input| xmltv::read(input, &mut import)) {
            trouble = Some(format!("the guide couldn't be read to its end: {why}"));
        }
        import.commit();
    }
    if let Some(e) = import.failure {
        return Err(saving(e));
    }
    if import.read == 0 {
        return Err(trouble.unwrap_or_else(|| "there are no programmes in the guide".into()));
    }
    drop(import.db);
    // So a power cut can't leave a file that's noted as finished but isn't.
    File::open(file)
        .and_then(|file| file.sync_all())
        .map_err(|e| format!("the guide couldn't be saved: {}", e.kind()))?;
    let summary = Summary {
        read: import.read,
        kept: import.kept,
        with: import.with.iter().filter(|with| **with).count(),
        channels: wanted.len(),
        trouble,
        ..Summary::default()
    };
    Ok((summary, import.trimmed))
}

fn new_file(file: &Path, wanted: &[String]) -> Result<Connection> {
    let mut db = Connection::open(file)?;
    db.busy_timeout(Duration::from_secs(5))?;
    // It's thrown away if anything goes wrong, so there's no need to be able to go back.
    db.pragma_update(None, "journal_mode", "OFF")?;
    db.pragma_update(None, "synchronous", "OFF")?;
    db.pragma_update(None, "cache_size", -8192)?;
    db.execute_batch(
        "CREATE TABLE channels (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
         CREATE TABLE programmes (
             channel INTEGER NOT NULL,
             start INTEGER NOT NULL,
             stop INTEGER NOT NULL,
             title TEXT NOT NULL,
             description TEXT,
             category TEXT,
             PRIMARY KEY (channel, start)
         ) WITHOUT ROWID",
    )?;
    let change = db.transaction()?;
    {
        let mut add = change.prepare("INSERT INTO channels (id, name) VALUES (?, ?)")?;
        for (i, name) in wanted.iter().enumerate() {
            add.execute(params![i, name])?;
        }
    }
    change.commit()?;
    Ok(db)
}

impl Import<'_> {
    fn commit(&mut self) {
        if std::mem::take(&mut self.waiting) > 0
            && let Err(e) = self.db.execute_batch("COMMIT")
        {
            self.failure.get_or_insert(e);
        }
    }

    fn add(&mut self, channel: &str, programme: &Programme) -> Result<()> {
        if self.waiting == 0 {
            self.db.execute_batch("BEGIN")?;
        }
        self.waiting += 1;
        // The first to start at a time stays, as some guides list a channel twice.
        let mut add = self.db.prepare_cached(
            "INSERT OR IGNORE INTO programmes (channel, start, stop, title, description, category)
             VALUES (?, ?, ?, ?, ?, ?)",
        )?;
        let Programme { start, stop, title, description, category } = programme;
        let description = description.as_deref().map(|text| cut(text, DESCRIPTION));
        for target in self.matcher.targets(channel) {
            self.kept += add.execute(params![target, start, stop, title, description, category])?;
            self.with[*target] = true;
        }
        Ok(())
    }
}

impl Guide for Import<'_> {
    fn channel(&mut self, id: &str, names: &[String]) {
        self.matcher.channel(id, names);
    }

    fn wants(&mut self, channel: &str, start: i64, stop: i64) -> bool {
        self.read += 1;
        if self.read.is_multiple_of(BATCH) {
            self.commit();
            if self.shown.elapsed() > SHOW {
                (self.show)();
                self.shown = Instant::now();
            }
            self.pacer.step();
        }
        if self.failure.is_some() || self.matcher.targets(channel).is_empty() {
            return false;
        }
        self.trimmed |= start >= self.to;
        start < self.to && stop > self.from && stop > start
    }

    fn programme(&mut self, channel: &str, programme: Programme) {
        if let Err(e) = self.add(channel, &programme) {
            self.failure.get_or_insert(e);
        }
    }
}

/// The start of a text, at most this long.
fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

/// Deletes what refreshes that were cut short have left behind.
pub fn tidy(store: &Store, folder: &Path) -> Result<()> {
    let mut query = store.0.prepare("SELECT file FROM guides UNION SELECT address FROM playlists")?;
    let used = query.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>>>()?;
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let guide = name.starts_with("guide-") && (name.ends_with(".db") || name.ends_with(".part"));
        let playlist = name.starts_with("playlist-") && name.ends_with(".m3u");
        let address = format!("{SAVED}{}", entry.path().display());
        if (guide || playlist) && !used.contains(&name) && !used.contains(&address) {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(())
}

impl Store {
    /// The names a playlist's channels have in its guide, once each.
    fn guide_ids(&self, playlist: i64) -> Result<Vec<String>> {
        let mut query = self.0.prepare(
            "SELECT DISTINCT guide_id FROM channels WHERE playlist = ? AND guide_id <> '' ORDER BY guide_id",
        )?;
        query.query_map([playlist], |row| row.get(0))?.collect()
    }

    fn known_guide(&self, playlist: i64) -> Result<Known> {
        let query = "SELECT file, inputs, trimmed, checked FROM guides WHERE playlist = ?";
        let known = self.0.query_row(query, [playlist], |row| {
            Ok(Known {
                file: row.get(0)?,
                inputs: row.get(1)?,
                trimmed: row.get(2)?,
                checked: row.get(3)?,
                sources: HashMap::new(),
            })
        });
        let mut known = known.optional()?.unwrap_or_default();
        let mut query = self.0.prepare("SELECT address, etag, modified, hash FROM guide_sources WHERE playlist = ?")?;
        let sources = query.query_map([playlist], |row| {
            Ok((row.get(0)?, (Version { etag: row.get(1)?, modified: row.get(2)? }, row.get(3)?)))
        })?;
        known.sources = sources.collect::<Result<_>>()?;
        Ok(known)
    }

    fn guide_checked(&self, playlist: i64, now: i64) -> Result<()> {
        self.0.execute("UPDATE guides SET checked = ? WHERE playlist = ?", [now, playlist]).map(|_| ())
    }

    /// Has a guide read from a file that isn't finished.
    fn use_guide(&self, playlist: i64, file: &str) -> Result<()> {
        self.0
            .execute("INSERT OR REPLACE INTO guides (playlist, file) VALUES (?, ?)", params![playlist, file])
            .map(|_| ())
    }

    fn forget_guide(&self, playlist: i64) -> Result<()> {
        self.0.execute("DELETE FROM guides WHERE playlist = ?", [playlist]).map(|_| ())
    }

    fn guide_imported(
        &mut self,
        playlist: i64,
        file: &str,
        inputs: &str,
        trimmed: bool,
        now: i64,
        got: &[(&String, Got)],
    ) -> Result<()> {
        let change = self.0.transaction()?;
        change.execute("DELETE FROM guides WHERE playlist = ?", [playlist])?;
        change.execute(
            "INSERT INTO guides (playlist, file, inputs, trimmed, checked) VALUES (?, ?, ?, ?, ?)",
            params![playlist, file, inputs, trimmed, now],
        )?;
        for (address, got) in got {
            change.execute(
                "INSERT OR REPLACE INTO guide_sources (playlist, address, etag, modified, hash) VALUES (?, ?, ?, ?, ?)",
                params![playlist, address, got.version.etag, got.version.modified, got.hash],
            )?;
        }
        change.commit()
    }
}

/// Reads channels' programmes.
pub struct Schedules {
    store: Store,
    folder: PathBuf,
    /// Each playlist's guide, if it has one.
    guides: HashMap<i64, Option<Connection>>,
}

impl Schedules {
    /// `file` is the main database.
    pub fn open(file: &Path) -> Result<Schedules> {
        let folder = file.parent().unwrap_or(Path::new("")).to_owned();
        Ok(Schedules { store: Store::open(file)?, folder, guides: HashMap::new() })
    }

    /// Looks again for which files the guides are in.
    pub fn renew(&mut self) {
        self.guides.clear();
    }

    fn guide(&self, playlist: i64) -> Result<Option<Connection>> {
        let Some(file) = self.store.known_guide(playlist)?.file else { return Ok(None) };
        let db = Connection::open_with_flags(self.folder.join(file), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(5))?;
        Ok(Some(db))
    }

    /// The channels that have programmes, by their playlists and names in the guides.
    pub fn known(&mut self) -> Result<HashSet<(i64, String)>> {
        let mut known = HashSet::new();
        for playlist in self.store.playlists()? {
            let Some(db) = self.guide(playlist.id)? else { continue };
            let mut query = db.prepare(
                "SELECT name FROM channels WHERE EXISTS (SELECT 1 FROM programmes WHERE channel = channels.id)",
            )?;
            for name in query.query_map([], |row| row.get(0))? {
                known.insert((playlist.id, name?));
            }
        }
        Ok(known)
    }

    /// Everything that's known to be on a channel, in order, and none of it overlapping.
    pub fn of(&mut self, playlist: i64, guide_id: &str) -> Result<Vec<Programme>> {
        if !self.guides.contains_key(&playlist) {
            let guide = self.guide(playlist)?;
            self.guides.insert(playlist, guide);
        }
        let Some(Some(db)) = self.guides.get(&playlist) else { return Ok(Vec::new()) };
        let mut query = db.prepare_cached(
            "SELECT start, stop, title, description, category FROM programmes
             WHERE channel = (SELECT id FROM channels WHERE name = ?) ORDER BY start",
        )?;
        let found = query.query_map([guide_id], |row| {
            Ok(Programme {
                start: row.get(0)?,
                stop: row.get(1)?,
                title: row.get(2)?,
                description: row.get(3)?,
                category: row.get(4)?,
            })
        })?;
        let mut found = found.collect::<Result<Vec<Programme>>>()?;
        for i in 1..found.len() {
            found[i - 1].stop = found[i - 1].stop.min(found[i].start);
        }
        Ok(found)
    }
}
