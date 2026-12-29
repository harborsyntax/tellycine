//! What the app remembers: playlists, their channels, your favourites, and where you left off. In
//! SQLite, so a refresh that fails or is cut short leaves the last good one in place. Guides are kept
//! in files of their own: see `guide`.

pub mod file;
pub mod guide;
pub mod pace;
pub mod refresh;

use playlists::xtream::Login;
use refresh::Fetched;
pub use rusqlite::Result;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use stream::http::Source;

/// Added to only at the end: each is run once, in order.
const VERSIONS: [&str; 2] = [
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
    /// Links to the guides to use: the ones given with it, or failing that the provider's own.
    pub guides: Vec<String>,
}

impl Playlist {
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
    pub source: Source,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Category {
    pub playlist: i64,
    pub name: String,
}

/// Every channel, playlist by playlist, each in its provider's order.
#[derive(Clone, Default)]
pub struct Lineup {
    /// The playlists' ids and names.
    pub playlists: Vec<(i64, String)>,
    pub categories: Vec<Category>,
    pub channels: Vec<Channel>,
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

    /// Makes these the playlists. One that was there already keeps its channels. If it has the same
    /// name but a new address or login, as when a provider moves, it only keeps its favourites, and its
    /// channels have to be read again.
    pub fn set_playlists(&mut self, playlists: &[file::Named]) -> Result<()> {
        let old = self.playlists()?;
        let change = self.0.transaction()?;
        let mut kept = Vec::new();
        for (position, new) in playlists.iter().enumerate() {
            let same = old.iter().find(|o| o.address == new.address && o.login == new.login && !kept.contains(&o.id));
            if let Some(same) = same {
                change.execute(
                    "UPDATE playlists SET name = ?, position = ?, own_guides = ? WHERE id = ?",
                    params![new.name, position, new.guides.join("\n"), same.id],
                )?;
                kept.push(same.id);
                continue;
            }
            let (username, password) = new.login.clone().unzip();
            let gone = |o: &Playlist| !playlists.iter().any(|n| n.address == o.address && n.login == o.login);
            let moved = old.iter().find(|o| o.name == new.name && gone(o) && !kept.contains(&o.id));
            if let Some(moved) = moved {
                change.execute(
                    "UPDATE playlists SET address = ?, username = ?, password = ?, position = ?, own_guides = ?,
                     guides = '', refreshed = NULL WHERE id = ?",
                    params![new.address, username, password, position, new.guides.join("\n"), moved.id],
                )?;
                change.execute("DELETE FROM channels WHERE playlist = ?", [moved.id])?;
                change.execute("DELETE FROM categories WHERE playlist = ?", [moved.id])?;
                kept.push(moved.id);
            } else {
                change.execute(
                    "INSERT INTO playlists (name, address, username, password, position, own_guides)
                     VALUES (?, ?, ?, ?, ?, ?)",
                    params![new.name, new.address, username, password, position, new.guides.join("\n")],
                )?;
            }
        }
        for old in old.iter().filter(|o| !kept.contains(&o.id)) {
            change.execute("DELETE FROM playlists WHERE id = ?", [old.id])?;
        }
        change.commit()
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let mut query = self.0.prepare(
            "SELECT id, name, address, username, password, refreshed, iif(own_guides = '', guides, own_guides)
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
            })
        })?;
        rows.collect()
    }

    /// Swaps in a playlist's new channels, all at once.
    pub fn refreshed(&mut self, playlist: i64, new: &Fetched, now: i64) -> Result<()> {
        let change = self.0.transaction()?;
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
            change.execute(
                "UPDATE playlists SET refreshed = ?, guides = ?, connections = ? WHERE id = ?",
                params![now, new.guides.join("\n"), new.connections, playlist],
            )?;
        }
        change.commit()
    }

    pub fn lineup(&self) -> Result<Lineup> {
        let mut out = Lineup::default();
        let mut categories = self.0.prepare("SELECT name FROM categories WHERE playlist = ? ORDER BY position")?;
        let mut channels = self.0.prepare(
            "SELECT id, name, number, category, address, user_agent, referrer, guide_id FROM channels
             WHERE playlist = ? ORDER BY position",
        )?;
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
                    source: Source {
                        address: row.get(4)?,
                        user_agent: row.get(5)?,
                        referrer: row.get(6)?,
                        patience: None,
                    },
                })
            })?;
            for channel in found {
                out.channels.push(channel?);
            }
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
        file::Named { name: name.into(), address: address.into(), login: None, guides: Vec::new() }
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
        store.set_playlists(&[named("One", "http://one"), named("Two", "http://two")]).unwrap();
        let ids: Vec<i64> = store.playlists().unwrap().iter().map(|p| p.id).collect();
        store.refreshed(ids[0], &fetched(&["a", "b", "c"]), 7).unwrap();
        store.refreshed(ids[1], &fetched(&["d", "e"]), 7).unwrap();
        assert_eq!(names(&store), ["a", "b", "c", "d", "e"]);

        let lineup = store.lineup().unwrap();
        let sport = |i: usize| &lineup.categories[lineup.channels[i].category.unwrap()];
        assert_eq!(*sport(4), Category { playlist: ids[1], name: "Sport".into() });
        assert_eq!(lineup.channels[4].number, Some(102));

        // Renamed and moved, one is the same; the other has gone, and a new one has nothing yet.
        store.set_playlists(&[named("New", "http://new"), named("Second", "http://two")]).unwrap();
        assert_eq!(names(&store), ["d", "e"]);
        let playlists = store.playlists().unwrap();
        assert_eq!((playlists[1].id, playlists[1].name.as_str()), (ids[1], "Second"));
        assert_eq!((playlists[0].refreshed, playlists[1].refreshed), (None, Some(7)));

        store.refreshed(ids[1], &fetched(&["f"]), 8).unwrap();
        assert_eq!(names(&store), ["f"]);
    }

    #[test]
    fn a_provider_that_moves_keeps_its_favourites() {
        let mut store = Store::in_memory().unwrap();
        store.set_playlists(&[named("One", "http://one"), named("Two", "http://two")]).unwrap();
        store.refreshed(1, &fetched(&["a", "b"]), 7).unwrap();
        store.refreshed(2, &fetched(&["c"]), 7).unwrap();
        store.set_favourite(1, "a", "a", true).unwrap();
        store.set_playlists(&[named("One", "http://elsewhere"), named("Two", "http://two")]).unwrap();
        assert_eq!((names(&store), store.favourites().unwrap().len()), (vec!["c".to_owned()], 1));
        let moved = &store.playlists().unwrap()[0];
        assert_eq!((moved.id, moved.address.as_str(), moved.refreshed), (1, "http://elsewhere", None));
        // Swapping names isn't moving.
        store.set_playlists(&[named("Two", "http://elsewhere"), named("One", "http://two")]).unwrap();
        let ids: Vec<i64> = store.playlists().unwrap().iter().map(|p| p.id).collect();
        assert_eq!((ids, names(&store)), (vec![1, 2], vec!["c".to_owned()]));
    }

    #[test]
    fn guides_given_replace_the_providers_own() {
        let mut store = Store::in_memory().unwrap();
        let mut playlist = named("One", "http://one");
        store.set_playlists(&[playlist.clone()]).unwrap();
        assert!(store.playlists().unwrap()[0].guides.is_empty());
        let new = Fetched { guides: vec!["http://g/1".into(), "http://g/2".into()], ..fetched(&["a"]) };
        store.refreshed(1, &new, 7).unwrap();
        assert_eq!(store.playlists().unwrap()[0].guides, ["http://g/1", "http://g/2"]);
        playlist.guides = vec!["http://mine".into()];
        store.set_playlists(&[playlist]).unwrap();
        let playlist = &store.playlists().unwrap()[0];
        assert_eq!((playlist.guides.len(), playlist.refreshed), (1, Some(7)));
        assert!(playlist.secrets().contains("http://mine"));
    }

    #[test]
    fn favourites_go_by_id_or_name() {
        let mut store = Store::in_memory().unwrap();
        store.set_playlists(&[named("One", "http://one")]).unwrap();
        store.set_favourite(1, "x", "BBC One", true).unwrap();
        store.set_favourite(1, "x", "BBC One", true).unwrap();
        store.set_favourite(1, "y", "ITV", true).unwrap();
        assert_eq!(store.favourites().unwrap().len(), 2);
        store.set_favourite(1, "new x", "BBC One", false).unwrap();
        assert_eq!(store.favourites().unwrap(), [(1, "y".into(), "ITV".into())]);
        // They go with their playlist.
        store.set_playlists(&[]).unwrap();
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
        store.set_playlists(&[named("One", "http://one")]).unwrap();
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
            store.set_playlists(&[named("One", "http://one")]).unwrap();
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
