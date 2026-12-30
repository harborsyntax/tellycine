//! The channels, and the lists they can be gone through in: all of them, the favourites, one
//! playlist's or one category's.

use store::{Channel, Lineup};

/// Which channel it was, to find it again when the playlist has been refreshed or the app opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub playlist: i64,
    pub id: String,
    pub name: String,
}

impl Mark {
    pub fn of(channel: &Channel) -> Mark {
        Mark { playlist: channel.playlist, id: channel.id.clone(), name: channel.name.clone() }
    }

    pub fn read(text: &str) -> Option<Mark> {
        let mut parts = text.splitn(3, '\t');
        let playlist = parts.next()?.parse().ok()?;
        Some(Mark { playlist, id: parts.next()?.to_owned(), name: parts.next()?.to_owned() })
    }

    pub fn write(&self) -> String {
        format!("{}\t{}\t{}", self.playlist, self.id, self.name)
    }
}

/// Which channels to go through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    All,
    Favourites,
    Playlist(i64),
    /// By its place in the lineup's categories, which changes with the lineup. See `Channels::write`.
    Category(usize),
}

#[derive(Default)]
pub struct Channels {
    lineup: Lineup,
    numbers: Vec<Option<i64>>,
    /// The favourites as they're remembered, and whether each channel is one.
    favourites: Vec<Mark>,
    favourite: Vec<bool>,
}

impl Channels {
    pub fn new(lineup: Lineup, favourites: Vec<Mark>) -> Channels {
        let mut channels = Channels { favourites, ..Channels::default() };
        channels.set_lineup(lineup);
        channels
    }

    pub fn set_lineup(&mut self, lineup: Lineup) {
        // Playlists without numbers of their own are numbered in order.
        self.numbers = Vec::with_capacity(lineup.channels.len());
        for playlist in lineup.channels.chunk_by(|a, b| a.playlist == b.playlist) {
            let own = playlist.iter().any(|c| c.number.is_some());
            self.numbers.extend((1..).zip(playlist).map(|(i, c)| if own { c.number } else { Some(i) }));
        }
        self.lineup = lineup;
        self.mark_favourites();
    }

    fn mark_favourites(&mut self) {
        self.favourite = vec![false; self.lineup.channels.len()];
        for at in self.favourites.iter().filter_map(|mark| self.find(mark)).collect::<Vec<_>>() {
            self.favourite[at] = true;
        }
    }

    pub fn len(&self) -> usize {
        self.lineup.channels.len()
    }

    pub fn get(&self, at: usize) -> Option<&Channel> {
        self.lineup.channels.get(at)
    }

    pub fn number(&self, at: usize) -> Option<i64> {
        self.numbers.get(at).copied().flatten()
    }

    pub fn numbers(&self) -> &[Option<i64>] {
        &self.numbers
    }

    /// The channel, by its name in the playlist's own terms, or failing that by what it's called.
    pub fn find(&self, mark: &Mark) -> Option<usize> {
        let of = |same: &dyn Fn(&Channel) -> bool| {
            self.lineup.channels.iter().position(|c| c.playlist == mark.playlist && same(c))
        };
        of(&|c| c.id == mark.id).or_else(|| of(&|c| c.name == mark.name))
    }

    /// The name of a channel's category.
    pub fn category(&self, channel: &Channel) -> Option<&str> {
        Some(&self.lineup.categories.get(channel.category?)?.name)
    }

    /// The name of a playlist, if there's more than one.
    pub fn playlist(&self, id: i64) -> Option<&str> {
        let found = self.lineup.playlists.iter().find(|(own, _)| *own == id)?;
        (self.lineup.playlists.len() > 1).then_some(&found.1)
    }

    pub fn has_playlist(&self, id: i64) -> bool {
        self.lineup.playlists.iter().any(|(own, _)| *own == id)
    }

    pub fn is_favourite(&self, at: usize) -> bool {
        self.favourite.get(at).copied().unwrap_or_default()
    }

    /// Makes a channel a favourite, or no longer one.
    pub fn set_favourite(&mut self, at: usize, on: bool) {
        let Some(mark) = self.get(at).map(Mark::of) else { return };
        self.favourites.retain(|old| old.playlist != mark.playlist || (old.id != mark.id && old.name != mark.name));
        if on {
            self.favourites.push(mark);
        }
        self.mark_favourites();
    }

    pub fn contains(&self, list: List, at: usize) -> bool {
        let Some(channel) = self.get(at) else { return false };
        match list {
            List::All => true,
            List::Favourites => self.is_favourite(at),
            List::Playlist(playlist) => channel.playlist == playlist,
            List::Category(category) => channel.category == Some(category),
        }
    }

    /// The places of a list's channels, in order.
    pub fn members(&self, list: List) -> Vec<usize> {
        (0..self.len()).filter(|at| self.contains(list, *at)).collect()
    }

    /// The list a channel belongs in when it isn't in the one it was being looked for in.
    pub fn home(&self, at: usize) -> List {
        self.get(at).and_then(|channel| channel.category).map_or(List::All, List::Category)
    }

    /// Every list there is to choose from, with how many channels it has.
    pub fn lists(&self) -> Vec<(List, usize)> {
        let mut playlists: Vec<usize> = vec![0; self.lineup.playlists.len()];
        let mut categories = vec![0; self.lineup.categories.len()];
        for channel in &self.lineup.channels {
            if let Some(i) = self.lineup.playlists.iter().position(|(id, _)| *id == channel.playlist) {
                playlists[i] += 1;
            }
            if let Some(count) = channel.category.and_then(|category| categories.get_mut(category)) {
                *count += 1;
            }
        }
        let mut out = vec![
            (List::Favourites, self.favourite.iter().filter(|on| **on).count()),
            (List::All, self.lineup.channels.len()),
        ];
        if playlists.len() > 1 {
            let all = self.lineup.playlists.iter().zip(playlists);
            out.extend(all.map(|((id, _), count)| (List::Playlist(*id), count)));
        }
        // Categories without channels are left out.
        let all = categories.into_iter().enumerate().filter(|(_, count)| *count > 0);
        out.extend(all.map(|(i, count)| (List::Category(i), count)));
        out
    }

    pub fn name(&self, list: List) -> &str {
        match list {
            List::All => "All channels",
            List::Favourites => "Favourites",
            List::Playlist(id) => self.playlist(id).unwrap_or("All channels"),
            List::Category(category) => self.lineup.categories.get(category).map_or("", |c| &c.name),
        }
    }

    /// Which playlist a category is from, if there's more than one.
    pub fn from(&self, list: List) -> Option<&str> {
        match list {
            List::Category(category) => self.playlist(self.lineup.categories.get(category)?.playlist),
            _ => None,
        }
    }

    /// A list in words that still mean something when the playlists have been refreshed.
    pub fn write(&self, list: List) -> String {
        match list {
            List::All => "all".into(),
            List::Favourites => "favourites".into(),
            List::Playlist(id) => format!("playlist\t{id}"),
            List::Category(category) => match self.lineup.categories.get(category) {
                Some(found) => format!("category\t{}\t{}", found.playlist, found.name),
                None => "all".into(),
            },
        }
    }

    /// The list in those words, if it's still there and has any channels.
    pub fn read(&self, text: &str) -> List {
        let mut parts = text.splitn(3, '\t');
        let kind = parts.next().unwrap_or_default();
        let playlist = parts.next().and_then(|id| id.parse().ok());
        let found = match (kind, playlist, parts.next()) {
            ("favourites", ..) => Some(List::Favourites),
            ("playlist", Some(id), _) => Some(List::Playlist(id)),
            ("category", Some(id), Some(name)) => {
                let same = |c: &store::Category| c.playlist == id && c.name == name;
                self.lineup.categories.iter().position(same).map(List::Category)
            }
            _ => None,
        };
        found.filter(|list| (0..self.len()).any(|at| self.contains(*list, at))).unwrap_or(List::All)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use store::Category;

    pub fn channel(playlist: i64, name: &str, number: Option<i64>, category: usize) -> Channel {
        Channel {
            playlist,
            id: format!("id {name}"),
            name: name.into(),
            number,
            category: Some(category),
            guide_id: Some(name.into()),
            source: stream::http::Source::new(format!("http://h/{name}")),
        }
    }

    pub fn lineup() -> Lineup {
        let category = |playlist, name: &str| Category { playlist, name: name.into() };
        Lineup {
            playlists: vec![(1, "One".into()), (2, "Two".into())],
            categories: vec![category(1, "News"), category(1, "Empty"), category(1, "Sport"), category(2, "All")],
            channels: vec![
                channel(1, "a", Some(1), 0),
                channel(1, "b", Some(2), 0),
                channel(1, "c", Some(12), 2),
                channel(1, "d", Some(120), 2),
                channel(2, "e", None, 3),
                channel(2, "f", None, 3),
            ],
        }
    }

    #[test]
    fn lists_have_favourites_and_playlists_first_and_no_empty_categories() {
        let mut channels = Channels::new(lineup(), Vec::new());
        channels.set_favourite(4, true);
        let lists: Vec<_> = channels.lists().into_iter().map(|(l, n)| (channels.name(l).to_owned(), n)).collect();
        let named = |name: &str, count| (name.to_owned(), count);
        assert_eq!(
            lists,
            [
                named("Favourites", 1),
                named("All channels", 6),
                named("One", 4),
                named("Two", 2),
                named("News", 2),
                named("Sport", 2),
                named("All", 2)
            ]
        );
        assert_eq!(channels.members(List::Category(2)), [2, 3]);
        assert_eq!((channels.home(3), channels.from(List::Category(3))), (List::Category(2), Some("Two")));
    }

    #[test]
    fn a_list_is_found_again_in_a_new_lineup() {
        let mut channels = Channels::new(lineup(), Vec::new());
        let sport = channels.write(List::Category(2));
        let mut new = lineup();
        new.categories.remove(1);
        new.channels.iter_mut().for_each(|c| c.category = c.category.map(|i| if i > 1 { i - 1 } else { i }));
        channels.set_lineup(new);
        assert_eq!(channels.read(&sport), List::Category(1));
        for list in [List::All, List::Playlist(2), List::Category(0)] {
            assert_eq!(channels.read(&channels.write(list)), list);
        }
        // Nothing in it, or gone.
        for text in ["favourites", "playlist\t9", "category\t1\tGone", "nonsense"] {
            assert_eq!(channels.read(text), List::All);
        }
    }

    #[test]
    fn favourites_are_still_known_when_an_id_changes() {
        let mut channels = Channels::new(lineup(), vec![Mark { playlist: 1, id: "old".into(), name: "b".into() }]);
        assert_eq!(channels.members(List::Favourites), [1]);
        channels.set_favourite(3, true);
        channels.set_favourite(1, false);
        assert_eq!(channels.members(List::Favourites), [3]);
        assert!(channels.is_favourite(3) && !channels.is_favourite(1));
    }

    #[test]
    fn a_channel_is_remembered_by_name_and_all() {
        let mark = Mark { playlist: 3, id: "x y".into(), name: "BBC\tOne".into() };
        assert_eq!(Mark::read(&mark.write()), Some(mark));
        assert_eq!(Mark::read("nonsense"), None);
    }
}
