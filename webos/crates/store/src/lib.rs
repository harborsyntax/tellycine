//! What the app remembers: playlists, their channels, your favourites, and where you left off. In
//! SQLite, so a refresh that fails or is cut short leaves the last good one in place. Guides are kept
//! in files of their own: see `guide`.

pub mod file;
pub mod guide;
pub mod logos;
pub mod pace;
pub mod refresh;

use playlists::xtream::Login;
use refresh::Fetched;
pub use rusqlite::Result;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use stream::http::Source;

/// Added to only at the end: each is run once, in order.
const VERSIONS: [&str; 4] = [
    "
    CREATE TABLE playlists (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        address TEXT NOT NULL,
        username TEXT,
        password TEXT,
        position INTEGER NOT NULL,
        refreshed INTEGER,
        guides TEXT NOT NULL DEFAULT '',
        connections INTEGER
    );
    CREATE TABLE categories (
        playlist INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
        position INTEGER NOT NULL,
        name TEXT NOT NULL,
        PRIMARY KEY (playlist, position)
    ) WITHOUT ROWID;
    CREATE TABLE channels (
        playlist INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
        position INTEGER NOT NULL,
        id TEXT NOT NULL,
        name TEXT NOT NULL,
        number INTEGER,
        category INTEGER,
        logo TEXT,
        address TEXT NOT NULL,
        guide_id TEXT,
        user_agent TEXT,
        referrer TEXT,
        catchup_kind TEXT,
        catchup_source TEXT,
        catchup_days INTEGER,
        PRIMARY KEY (playlist, position)
    ) WITHOUT ROWID;
    CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
",
    "
    ALTER TABLE playlists ADD COLUMN own_guides TEXT NOT NULL DEFAULT '';
    -- Which file each playlist's guide is in, what it was made from, whether later programmes were
    -- left out of it, and when it was last known to be up to date.
    CREATE TABLE guides (
        playlist INTEGER PRIMARY KEY REFERENCES playlists ON DELETE CASCADE,
        file TEXT NOT NULL,
        inputs TEXT,
        trimmed INTEGER NOT NULL DEFAULT 0,
        checked INTEGER
    );
    CREATE TABLE guide_sources (
        playlist INTEGER NOT NULL REFERENCES guides ON DELETE CASCADE,
        address TEXT NOT NULL,
        etag TEXT,
        modified TEXT,
        hash TEXT NOT NULL,
        PRIMARY KEY (playlist, address)
    ) WITHOUT ROWID;
    CREATE TABLE favourites (
        playlist INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
        id TEXT NOT NULL,
        name TEXT NOT NULL,
        PRIMARY KEY (playlist, id)
    ) WITHOUT ROWID;
",
    "
    -- Whether the provider's own guides are used as well as the ones given.
    ALTER TABLE playlists ADD COLUMN combine INTEGER NOT NULL DEFAULT 0;
    -- The sound track chosen for a channel, in the player's own terms.
    CREATE TABLE sounds (
        playlist INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
        id TEXT NOT NULL,
        sound TEXT NOT NULL,
        PRIMARY KEY (playlist, id)
    ) WITHOUT ROWID;
",
    "
    -- Categories that aren't shown. By name, which is what stays the same when a playlist's refreshed.
    CREATE TABLE hidden_categories (
        playlist INTEGER NOT NULL REFERENCES playlists ON DELETE CASCADE,
        name TEXT NOT NULL,
        PRIMARY KEY (playlist, name)
    ) WITHOUT ROWID;
",
];

#[derive(Clone, PartialEq)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    /// An M3U link, or an Xtream server's address with its login.
    pub address: String,
    pub login: Option<(String, String)>,
    /// When its channels were last read, in seconds since 1970.
    pub refreshed: Option<i64>,
    /// Links to the guides to use: the ones given with it, the provider's own, or both.
    pub guides: Vec<String>,
    /// How many channels its provider allows at once, if it says.
    pub connections: Option<i64>,
}

/// How a playlist's doing.
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub id: i64,
    pub name: String,
    pub channels: usize,
    /// When its channels were last read, and its guide last known to be up to date, in seconds since
    /// 1970.
    pub refreshed: Option<i64>,
    pub guide: Option<i64>,
}

impl Playlist {
    /// One that hasn't been added yet, to read it first.
    pub fn new(named: &file::Named) -> Playlist {
        Playlist {
            id: 0,
            name: named.name.clone(),
            address: named.address.clone(),
            login: named.login.clone(),
            refreshed: None,
            guides: named.guides.clone(),
            connections: None,
        }
    }

    /// The Xtream account it's from: as typed, or the one in an M3U link.
    pub fn account(&self) -> Option<Login> {
        match &self.login {
            Some((username, password)) => Some(Login::new(&self.address, username, password)),
            None => Login::from_link(&self.address),
        }
    }

    /// Everything about it that has to stay out of the log.
    pub fn secrets(&self) -> String {
        let (username, password) = self.login.as_ref().map_or(("", ""), |(u, p)| (u, p));
        format!("{} {username} {password} {}", self.address, self.guides.join(" "))
    }
}

#[derive(Clone, PartialEq)]
pub struct Channel {
    pub playlist: i64,
    /// Its name in the playlist's own terms, which stays the same when the playlist is refreshed.
    pub id: String,
    pub name: String,
    pub number: Option<i64>,
    /// Its place in `Lineup::categories`.
    pub category: Option<usize>,
    /// What it's called in its playlist's guide.
    pub guide_id: Option<String>,
    /// The address of its logo.
    pub logo: Option<Arc<str>>,
    pub source: Source,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Category {
    pub playlist: i64,
    pub name: String,
}

/// Every channel that's shown, playlist by playlist, each in its provider's order.
#[derive(Clone, Default)]
pub struct Lineup {
    /// The playlists' ids and names.
    pub playlists: Vec<(i64, String)>,
    pub categories: Vec<Category>,
    pub channels: Vec<Channel>,
    /// How many channels are in categories that aren't shown.
    pub hidden: usize,
    /// How many channels a playlist's provider allows at once, by the playlist's id, for those that say.
    pub connections: HashMap<i64, i64>,
}

pub struct Store(Connection);

impl Store {
    pub fn open(file: &Path) -> Result<Store> {
        Store::set_up(Connection::open(file)?)
    }

    pub fn in_memory() -> Result<Store> {
        Store::set_up(Connection::open_in_memory()?)
    }

    fn set_up(mut db: Connection) -> Result<Store> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        // Reading carries on while a refresh writes.
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let version: usize = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        for (i, sql) in VERSIONS.iter().enumerate().skip(version) {
            let change = db.transaction()?;
            change.execute_batch(sql)?;
            change.pragma_update(None, "user_version", i + 1)?;
            change.commit()?;
        }
        Ok(Store(db))
    }

    /// Adds these playlists, ahead of any others. One that's here already keeps its channels. If it has
    /// the same name but a new address or login, as when a provider moves, it only keeps its favourites
    /// and choices, and its channels have to be read again. Gives their ids.
    pub fn add_playlists(&mut self, playlists: &[file::Named]) -> Result<Vec<i64>> {
        let old = self.playlists()?;
        let change = self.0.transaction()?;
        let mut added: Vec<i64> = Vec::new();
        for new in playlists {
            let same = old.iter().find(|o| o.address == new.address && o.login == new.login && !added.contains(&o.id));
            if let Some(same) = same {
                change.execute(
                    "UPDATE playlists SET name = ?, own_guides = ?, combine = ? WHERE id = ?",
                    params![new.name, new.guides.join("\n"), new.combine, same.id],
                )?;
                added.push(same.id);
                continue;
            }
            let (username, password) = new.login.clone().unzip();
            let gone = |o: &Playlist| !playlists.iter().any(|n| n.address == o.address && n.login == o.login);
            let moved = old.iter().find(|o| o.name == new.name && gone(o) && !added.contains(&o.id));
            if let Some(moved) = moved {
                change.execute(
                    "UPDATE playlists SET address = ?, username = ?, password = ?, own_guides = ?, combine = ?,
                     guides = '', refreshed = NULL WHERE id = ?",
                    params![new.address, username, password, new.guides.join("\n"), new.combine, moved.id],
                )?;
                change.execute("DELETE FROM channels WHERE playlist = ?", [moved.id])?;
                change.execute("DELETE FROM categories WHERE playlist = ?", [moved.id])?;
                added.push(moved.id);
            } else {
                change.execute(
                    // An id that hasn't been used before, as a refresh of one that's gone may still be going.
                    "INSERT INTO playlists (id, name, address, username, password, position, own_guides, combine)
                     VALUES (1 + max(
                             coalesce((SELECT max(id) FROM playlists), 0),
                             coalesce((SELECT CAST(value AS INTEGER) FROM settings WHERE name = 'highest playlist'), 0)
                         ), ?, ?, ?, ?, 0, ?, ?)",
                    params![new.name, new.address, username, password, new.guides.join("\n"), new.combine],
                )?;
                added.push(change.last_insert_rowid());
            }
        }
        let others = old.iter().map(|o| o.id).filter(|id| !added.contains(id));
        for (position, id) in added.iter().copied().chain(others).enumerate() {
            change.execute("UPDATE playlists SET position = ? WHERE id = ?", params![position, id])?;
        }
        change.commit()?;
        Ok(added)
    }

    /// Adds a playlist after the others, with the channels that have been read from it. One that's here
    /// already is updated where it is.
    pub fn add(&mut self, new: &file::Named, channels: &Fetched, now: i64) -> Result<i64> {
        let order: Vec<i64> = self.playlists()?.iter().map(|p| p.id).collect();
        let id = self.add_playlists(std::slice::from_ref(new))?[0];
        let last = order.iter().position(|old| *old == id).unwrap_or(order.len());
        let others = order.iter().filter(|old| **old != id);
        let order: Vec<i64> = others.clone().take(last).chain([&id]).chain(others.skip(last)).copied().collect();
        for (position, id) in order.iter().enumerate() {
            self.0.execute("UPDATE playlists SET position = ? WHERE id = ?", params![position, id])?;
        }
        self.refreshed(id, channels, now)?;
        Ok(id)
    }

    /// Removes a playlist and everything that goes with it.
    pub fn remove(&mut self, playlist: i64) -> Result<()> {
        let highest = self.setting("highest playlist")?.and_then(|id| id.parse().ok()).unwrap_or(0).max(playlist);
        self.set("highest playlist", &highest.to_string())?;
        self.0.execute("DELETE FROM playlists WHERE id = ?", [playlist]).map(|_| ())
    }

    pub fn details(&self) -> Result<Vec<Details>> {
        let mut query = self.0.prepare(
            "SELECT id, name, (SELECT count(*) FROM channels WHERE playlist = p.id), refreshed,
                 (SELECT checked FROM guides WHERE playlist = p.id)
             FROM playlists AS p ORDER BY position",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Details {
                id: row.get(0)?,
                name: row.get(1)?,
                channels: row.get(2)?,
                refreshed: row.get(3)?,
                guide: row.get(4)?,
            })
        })?;
        rows.collect()
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut query = self.0.prepare(
            "SELECT id, name, address, username, password, refreshed,
                 iif(own_guides = '', guides, own_guides || iif(combine, char(10) || guides, '')), connections
             FROM playlists ORDER BY position",
        )?;
        let rows = query.query_map([], |row| {
            Ok(Playlist {
                id: row.get(0)?,
                name: row.get(1)?,
                address: row.get(2)?,
                login: row.get::<_, Option<String>>(3)?.zip(row.get(4)?),
                refreshed: row.get(5)?,
                guides: row.get::<_, String>(6)?.lines().map(str::to_owned).collect(),
                // Some say 0 for as many as you like.
                connections: row.get::<_, Option<i64>>(7)?.filter(|most| *most > 0),
            })
        })?;
        rows.collect()
    }

    /// Swaps in a playlist's new channels, all at once. Nothing happens if it's been removed meanwhile.
    pub fn refreshed(&mut self, playlist: i64, new: &Fetched, now: i64) -> Result<()> {
        let change = self.0.transaction()?;
        let there = change.execute(
            "UPDATE playlists SET refreshed = ?, guides = ?, connections = ? WHERE id = ?",
            params![now, new.guides.join("\n"), new.connections, playlist],
        )?;
        if there == 0 {
            return Ok(());
        }
        change.execute("DELETE FROM channels WHERE playlist = ?", [playlist])?;
        change.execute("DELETE FROM categories WHERE playlist = ?", [playlist])?;
        {
            let mut add = change.prepare("INSERT INTO categories (playlist, position, name) VALUES (?, ?, ?)")?;
            for (position, name) in new.categories.iter().enumerate() {
                add.execute(params![playlist, position, name])?;
            }
            let mut add = change.prepare(
                "INSERT INTO channels (playlist, position, id, name, number, category, logo, address, guide_id,
                     user_agent, referrer, catchup_kind, catchup_source, catchup_days)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )?;
            for (position, c) in new.channels.iter().enumerate() {
                add.execute(params![
                    playlist,
                    position,
                    c.id,
                    c.name,
                    c.number,
                    c.category,
                    c.logo,
                    c.source.address,
                    c.guide_id,
                    c.source.user_agent,
                    c.source.referrer,
                    c.catchup.kind,
                    c.catchup.source,
                    c.catchup.days,
                ])?;
            }
        }
        change.commit()
    }

    pub fn lineup(&self) -> Result<Lineup> {
        let mut out = Lineup::default();
        let mut categories = self.0.prepare("SELECT name FROM categories WHERE playlist = ? ORDER BY position")?;
        // Playlists without numbers of their own are numbered in order, whatever's hidden.
        let mut channels = self.0.prepare(
            "SELECT id, name,
                 iif(EXISTS (SELECT 1 FROM channels WHERE playlist = ?1 AND number IS NOT NULL), number, position + 1),
                 category, address, user_agent, referrer, guide_id, logo
             FROM channels WHERE playlist = ?1 AND (category IS NULL OR category NOT IN (
                 SELECT position FROM categories JOIN hidden_categories USING (playlist, name) WHERE playlist = ?1
             )) ORDER BY position",
        )?;
        let mut count = self.0.prepare("SELECT count(*) FROM channels WHERE playlist = ?")?;
        for playlist in self.playlists()? {
            let first = out.categories.len();
            for name in categories.query_map([playlist.id], |row| row.get(0))? {
                out.categories.push(Category { playlist: playlist.id, name: name? });
            }
            let found = channels.query_map([playlist.id], |row| {
                Ok(Channel {
                    playlist: playlist.id,
                    id: row.get(0)?,
                    name: row.get(1)?,
                    number: row.get(2)?,
                    category: row.get::<_, Option<usize>>(3)?.map(|category| first + category),
                    guide_id: row.get(7)?,
                    logo: row.get(8)?,
                    source: Source {
                        address: row.get(4)?,
                        user_agent: row.get(5)?,
                        referrer: row.get(6)?,
                        patience: None,
                    },
                })
            })?;
            let before = out.channels.len();
            for channel in found {
                out.channels.push(channel?);
            }
            let all: usize = count.query_row([playlist.id], |row| row.get(0))?;
            out.hidden += all - (out.channels.len() - before);
            out.connections.extend(playlist.connections.map(|most| (playlist.id, most)));
            out.playlists.push((playlist.id, playlist.name));
        }
        Ok(out)
    }

    /// Channels that are favourites: their playlists, ids and names.
    pub fn favourites(&self) -> Result<Vec<(i64, String, String)>> {
        let mut query = self.0.prepare("SELECT playlist, id, name FROM favourites")?;
        query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
    }

    pub fn set_favourite(&self, playlist: i64, id: &str, name: &str, on: bool) -> Result<()> {
        if on {
            let add = "INSERT OR REPLACE INTO favourites (playlist, id, name) VALUES (?, ?, ?)";
            self.0.execute(add, params![playlist, id, name])?;
        } else {
            // By name too, as an id can change when the playlist's refreshed.
            let remove = "DELETE FROM favourites WHERE playlist = ? AND (id = ? OR name = ?)";
            self.0.execute(remove, params![playlist, id, name])?;
        }
        Ok(())
    }

    /// A playlist's categories that have channels, in its provider's order, and how many each has.
    pub fn categories(&self, playlist: i64) -> Result<Vec<(String, usize)>> {
        let mut query = self.0.prepare(
            "SELECT name, count(*) FROM (SELECT category FROM channels WHERE playlist = ?1) AS c
             JOIN categories ON playlist = ?1 AND position = c.category GROUP BY name ORDER BY min(position)",
        )?;
        query.query_map([playlist], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
    }

    /// The categories that aren't shown: their playlists and names.
    pub fn hidden(&self) -> Result<Vec<(i64, String)>> {
        let mut query = self.0.prepare("SELECT playlist, name FROM hidden_categories")?;
        query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect()
    }

    /// Hides some of a playlist's categories, or shows them again.
    pub fn set_hidden(&mut self, playlist: i64, names: &[String], on: bool) -> Result<()> {
        let change = self.0.transaction()?;
        {
            let mut set = change.prepare(if on {
                "INSERT OR IGNORE INTO hidden_categories (playlist, name) VALUES (?, ?)"
            } else {
                "DELETE FROM hidden_categories WHERE playlist = ? AND name = ?"
            })?;
            for name in names {
                set.execute(params![playlist, name])?;
            }
        }
        change.commit()
    }

    /// The sound tracks chosen: their channels' playlists and ids, and which.
    pub fn sounds(&self) -> Result<Vec<(i64, String, String)>> {
        let mut query = self.0.prepare("SELECT playlist, id, sound FROM sounds")?;
        query.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect()
    }

    pub fn set_sound(&self, playlist: i64, id: &str, sound: &str) -> Result<()> {
        let add = "INSERT OR REPLACE INTO sounds (playlist, id, sound) VALUES (?, ?, ?)";
        self.0.execute(add, params![playlist, id, sound]).map(|_| ())
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        self.0.query_row("SELECT value FROM settings WHERE name = ?", [name], |row| row.get(0)).optional()
    }

    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        self.0.execute("INSERT OR REPLACE INTO settings (name, value) VALUES (?, ?)", [name, value]).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refresh::Found;

    fn named(name: &str, address: &str) -> file::Named {
        file::Named { name: name.into(), address: address.into(), login: None, guides: Vec::new(), combine: false }
    }

    fn fetched(names: &[&str]) -> Fetched {
        let channel = |(i, name): (usize, &&str)| Found {
            id: format!("id {name}"),
            name: (*name).into(),
            number: Some(i as i64 + 101),
            category: Some(i % 2),
            source: Source::new(format!("http://h/{name}")),
            ..Found::default()
        };
        Fetched {
            categories: vec!["News".into(), "Sport".into()],
            channels: names.iter().enumerate().map(channel).collect(),
            ..Fetched::default()
        }
    }

    fn names(store: &Store) -> Vec<String> {
        store.lineup().unwrap().channels.into_iter().map(|c| c.name).collect()
    }

    #[test]
    fn playlists_keep_their_channels_until_refreshed_or_removed() {
        let mut store = Store::in_memory().unwrap();
        store.add_playlists(&[named("One", "http://one"), named("Two", "http://two")]).unwrap();
        let ids: Vec<i64> = store.playlists().unwrap().iter().map(|p| p.id).collect();
        store.refreshed(ids[0], &fetched(&["a", "b", "c"]), 7).unwrap();
        store.refreshed(ids[1], &fetched(&["d", "e"]), 7).unwrap();
        assert_eq!(names(&store), ["a", "b", "c", "d", "e"]);

        let lineup = store.lineup().unwrap();
        let sport = |i: usize| &lineup.categories[lineup.channels[i].category.unwrap()];
        assert_eq!(*sport(4), Category { playlist: ids[1], name: "Sport".into() });
        assert_eq!(lineup.channels[4].number, Some(102));

        // Renamed and moved, one is the same; a new one has nothing yet; the other stays, after them.
        store.add_playlists(&[named("New", "http://new"), named("Second", "http://two")]).unwrap();
        assert_eq!(names(&store), ["d", "e", "a", "b", "c"]);
        let playlists = store.playlists().unwrap();
        assert_eq!((playlists[1].id, playlists[1].name.as_str()), (ids[1], "Second"));
        assert_eq!((playlists[0].refreshed, playlists[1].refreshed), (None, Some(7)));

        store.refreshed(ids[1], &fetched(&["f"]), 8).unwrap();
        store.remove(ids[0]).unwrap();
        assert_eq!(names(&store), ["f"]);
        // A refresh that was under way when it was removed.
        store.refreshed(ids[0], &fetched(&["g"]), 9).unwrap();
        assert_eq!(names(&store), ["f"]);
    }

    #[test]
    fn one_added_goes_last_and_one_changed_stays_put() {
        let mut store = Store::in_memory().unwrap();
        store.add(&named("One", "http://one"), &fetched(&["a"]), 7).unwrap();
        store.add(&named("Two", "http://two"), &fetched(&["b"]), 7).unwrap();
        store.add(&named("Three", "http://three"), &fetched(&["c"]), 7).unwrap();
        assert_eq!(names(&store), ["a", "b", "c"]);
        store.add(&named("Two", "http://elsewhere"), &fetched(&["d", "e"]), 8).unwrap();
        assert_eq!(names(&store), ["a", "d", "e", "c"]);
        let details = store.details().unwrap();
        let two = Details { id: 2, name: "Two".into(), channels: 2, refreshed: Some(8), guide: None };
        assert_eq!((details.len(), &details[1]), (3, &two));
    }

    #[test]
    fn a_channels_sound_is_kept_until_its_playlist_goes() {
        let mut store = Store::in_memory().unwrap();
        store.add(&named("One", "http://one"), &fetched(&["a"]), 7).unwrap();
        store.set_sound(1, "id a", "first").unwrap();
        store.set_sound(1, "id a", "second").unwrap();
        assert_eq!(store.sounds().unwrap(), [(1, "id a".into(), "second".into())]);
        store.remove(1).unwrap();
        assert!(store.sounds().unwrap().is_empty());
        // Its id isn't used again.
        assert_eq!(store.add(&named("Two", "http://two"), &fetched(&["a"]), 7).unwrap(), 2);
    }

    #[test]
    fn hidden_categories_stay_hidden_through_refreshes() {
        let mut store = Store::in_memory().unwrap();
        let mut unnumbered = fetched(&["a", "b", "c", "d"]);
        unnumbered.channels.iter_mut().for_each(|c| c.number = None);
        store.add(&named("One", "http://one"), &unnumbered, 7).unwrap();
        store.add(&named("Two", "http://two"), &fetched(&["e", "f"]), 7).unwrap();
        store.set_hidden(1, &["News".into(), "Gone".into()], true).unwrap();
        assert_eq!(names(&store), ["b", "d", "e", "f"]);
        // The numbers are what they were with everything shown.
        let numbers = |store: &Store| store.lineup().unwrap().channels.iter().map(|c| c.number).collect::<Vec<_>>();
        assert_eq!(numbers(&store), [Some(2), Some(4), Some(101), Some(102)]);
        store.refreshed(1, &fetched(&["g", "h", "i"]), 8).unwrap();
        assert_eq!((names(&store), store.lineup().unwrap().hidden), (["h", "e", "f"].map(str::to_owned).to_vec(), 2));
        assert_eq!(store.categories(1).unwrap(), [("News".to_owned(), 2), ("Sport".to_owned(), 1)]);
        store.set_hidden(1, &["News".into()], false).unwrap();
        assert_eq!((names(&store).len(), store.hidden().unwrap()), (5, vec![(1, "Gone".to_owned())]));
        store.remove(1).unwrap();
        assert!(store.hidden().unwrap().is_empty());
    }

    #[test]
    fn a_provider_that_moves_keeps_its_favourites() {
        let mut store = Store::in_memory().unwrap();
        store.add_playlists(&[named("One", "http://one"), named("Two", "http://two")]).unwrap();
        store.refreshed(1, &fetched(&["a", "b"]), 7).unwrap();
        store.refreshed(2, &fetched(&["c"]), 7).unwrap();
        store.set_favourite(1, "a", "a", true).unwrap();
        store.add_playlists(&[named("One", "http://elsewhere"), named("Two", "http://two")]).unwrap();
        assert_eq!((names(&store), store.favourites().unwrap().len()), (vec!["c".to_owned()], 1));
        let moved = &store.playlists().unwrap()[0];
        assert_eq!((moved.id, moved.address.as_str(), moved.refreshed), (1, "http://elsewhere", None));
        // Swapping names isn't moving.
        store.add_playlists(&[named("Two", "http://elsewhere"), named("One", "http://two")]).unwrap();
        let ids: Vec<i64> = store.playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!((ids, names(&store)), (vec![1, 2], vec!["c".to_owned()]));
    }

    #[test]
    fn guides_given_replace_the_providers_own() {
        let mut store = Store::in_memory().unwrap();
        let mut playlist = named("One", "http://one");
        store.add_playlists(&[playlist.clone()]).unwrap();
        assert!(store.playlists().unwrap()[0].guides.is_empty());
        let new = Fetched { guides: vec!["http://g/1".into(), "http://g/2".into()], ..fetched(&["a"]) };
        store.refreshed(1, &new, 7).unwrap();
        assert_eq!(store.playlists().unwrap()[0].guides, ["http://g/1", "http://g/2"]);
        playlist.guides = vec!["http://mine".into()];
        store.add_playlists(&[playlist.clone()]).unwrap();
        let kept = &store.playlists().unwrap()[0];
        assert_eq!((kept.guides.len(), kept.refreshed), (1, Some(7)));
        assert!(kept.secrets().contains("http://mine"));
        playlist.combine = true;
        store.add_playlists(&[playlist]).unwrap();
        assert_eq!(store.playlists().unwrap()[0].guides, ["http://mine", "http://g/1", "http://g/2"]);
    }

    #[test]
    fn favourites_go_by_id_or_name() {
        let mut store = Store::in_memory().unwrap();
        store.add_playlists(&[named("One", "http://one")]).unwrap();
        store.set_favourite(1, "x", "BBC One", true).unwrap();
        store.set_favourite(1, "x", "BBC One", true).unwrap();
        store.set_favourite(1, "y", "ITV", true).unwrap();
        assert_eq!(store.favourites().unwrap().len(), 2);
        store.set_favourite(1, "new x", "BBC One", false).unwrap();
        assert_eq!(store.favourites().unwrap(), [(1, "y".into(), "ITV".into())]);
        // They go with their playlist.
        store.remove(1).unwrap();
        assert!(store.favourites().unwrap().is_empty());
    }

    #[test]
    fn a_database_from_an_older_version_is_brought_up_to_date() {
        let folder = std::env::temp_dir().join(format!("tellycine-older-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("test.db");
        {
            let old = Connection::open(&file).unwrap();
            old.execute_batch(VERSIONS[0]).unwrap();
            old.pragma_update(None, "user_version", 1).unwrap();
            old.execute_batch(
                "INSERT INTO playlists (name, address, position, refreshed, guides) VALUES ('One', 'http://one', 0, 5, 'http://g');
                 INSERT INTO channels (playlist, position, id, name, address, guide_id) VALUES (1, 0, 'a', 'A', 'http://a', 'a.uk')",
            )
            .unwrap();
        }
        let mut store = Store::open(&file).unwrap();
        store.add_playlists(&[named("One", "http://one")]).unwrap();
        assert_eq!(store.playlists().unwrap()[0].guides, ["http://g"]);
        assert_eq!(store.lineup().unwrap().channels[0].guide_id.as_deref(), Some("a.uk"));
        drop(store);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn settings_and_channels_are_there_next_time() {
        let folder = std::env::temp_dir().join(format!("tellycine-store-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("test.db");
        {
            let mut store = Store::open(&file).unwrap();
            store.add_playlists(&[named("One", "http://one")]).unwrap();
            store.refreshed(1, &fetched(&["a"]), 1).unwrap();
            assert_eq!(store.setting("last").unwrap(), None);
            store.set("last", "x").unwrap();
            store.set("last", "y").unwrap();
        }
        let store = Store::open(&file).unwrap();
        assert_eq!(store.setting("last").unwrap().as_deref(), Some("y"));
        assert_eq!(names(&store), ["a"]);
        drop(store);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
