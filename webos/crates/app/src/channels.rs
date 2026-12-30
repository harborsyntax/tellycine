//! The channels, and the lists they can be gone through in: all of them, the favourites or one
//! category's, from one playlist or all of them.

use std::collections::{HashMap, HashSet};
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

/// Which channels to go through: some of one playlist's, or of all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct List {
    pub playlist: Option<i64>,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    All,
    Favourites,
    /// By the place in the lineup of the first category with its name, which changes with the lineup.
    /// Those with the same name are one. See `Channels::write`.
    Category(usize),
}

impl List {
    pub const ALL: List = List { playlist: None, kind: Kind::All };
}

/// How the lists are put in order, and whether channels that nothing's known of are left out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Arranged {
    pub categories_by_name: bool,
    pub channels_by_name: bool,
    pub with_guide: bool,
}

impl Arranged {
    pub fn read(text: &str) -> Arranged {
        let has = |word: &str| text.split(' ').any(|own| own == word);
        Arranged { categories_by_name: has("categories"), channels_by_name: has("channels"), with_guide: has("guide") }
    }

    pub fn write(self) -> String {
        let words =
            [(self.categories_by_name, "categories"), (self.channels_by_name, "channels"), (self.with_guide, "guide")];
        words.into_iter().filter(|(on, _)| *on).map(|(_, word)| word).collect::<Vec<_>>().join(" ")
    }
}

/// What to sort a name by, so that case doesn't matter and 10 comes after 9.
pub fn by_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    let mut digits = String::new();
    for letter in name.trim().chars().map(Some).chain([None]) {
        if let Some(digit) = letter.filter(char::is_ascii_digit) {
            digits.push(digit);
            continue;
        }
        if !digits.is_empty() {
            out += &format!("{:0>9}", digits.trim_start_matches('0'));
            digits.clear();
        }
        out.extend(letter.into_iter().flat_map(char::to_lowercase));
    }
    out
}

/// Channels' playlists and names in their guides, for those that have programmes.
pub type Known = HashSet<(i64, String)>;

#[derive(Default)]
pub struct Channels {
    lineup: Lineup,
    /// The favourites as they're remembered, and whether each channel is one.
    favourites: Vec<Mark>,
    favourite: Vec<bool>,
    /// For each category, the first with its name in its own playlist, and in any.
    own: Vec<usize>,
    merged: Vec<usize>,
    arranged: Arranged,
    /// Where each channel comes in order.
    order: Vec<usize>,
    /// Whether to leave each channel out for having no programmes.
    known: Known,
    unknown: Vec<bool>,
}

impl Channels {
    pub fn new(lineup: Lineup, favourites: Vec<Mark>) -> Channels {
        let mut channels = Channels { favourites, ..Channels::default() };
        channels.set_lineup(lineup);
        channels
    }

    pub fn set_lineup(&mut self, lineup: Lineup) {
        let (mut own, mut merged) = (HashMap::new(), HashMap::new());
        (self.own, self.merged) = (Vec::new(), Vec::new());
        for (i, category) in lineup.categories.iter().enumerate() {
            let name = category.name.trim().to_lowercase();
            self.merged.push(*merged.entry(name.clone()).or_insert(i));
            self.own.push(*own.entry((category.playlist, name)).or_insert(i));
        }
        self.lineup = lineup;
        self.mark_favourites();
        self.arrange(self.arranged);
        self.mark_unknown();
    }

    pub fn arranged(&self) -> Arranged {
        self.arranged
    }

    pub fn arrange(&mut self, arranged: Arranged) {
        self.arranged = arranged;
        self.order = (0..self.len()).collect();
        if arranged.channels_by_name {
            let mut places = self.order.clone();
            places.sort_by_cached_key(|at| by_name(&self.lineup.channels[*at].name));
            places.into_iter().enumerate().for_each(|(order, at)| self.order[at] = order);
        }
    }

    /// Where a channel comes in the lists' order.
    pub fn order(&self, at: usize) -> usize {
        self.order.get(at).copied().unwrap_or(at)
    }

    /// Takes which channels have programmes.
    pub fn set_known(&mut self, known: Known) {
        self.known = known;
        self.mark_unknown();
    }

    fn mark_unknown(&mut self) {
        // Of a playlist with no guide at all, they'd all be.
        let guides: HashSet<i64> = self.known.iter().map(|(playlist, _)| *playlist).collect();
        let known = |channel: &Channel| {
            let id = channel.guide_id.clone().unwrap_or_default();
            !guides.contains(&channel.playlist) || self.known.contains(&(channel.playlist, id))
        };
        self.unknown = self.lineup.channels.iter().map(|channel| !known(channel)).collect();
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

    /// Whether there are channels, but all of them are in categories that aren't shown.
    pub fn all_hidden(&self) -> bool {
        self.len() == 0 && self.lineup.hidden > 0
    }

    pub fn get(&self, at: usize) -> Option<&Channel> {
        self.lineup.channels.get(at)
    }

    pub fn number(&self, at: usize) -> Option<i64> {
        self.get(at)?.number
    }

    pub fn numbers(&self) -> impl Iterator<Item = Option<i64>> {
        self.lineup.channels.iter().map(|channel| channel.number)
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

    /// How many channels a playlist's provider allows at once, if it says.
    pub fn connections(&self, playlist: i64) -> Option<i64> {
        self.lineup.connections.get(&playlist).copied()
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

    /// The category that a channel counts as being in, among one playlist's or everyone's.
    fn counted(&self, channel: &Channel, playlist: Option<i64>) -> Option<usize> {
        (if playlist.is_some() { &self.own } else { &self.merged }).get(channel.category?).copied()
    }

    /// Whether a channel's in a list, even if it's left out of it for having no programmes.
    pub fn contains(&self, list: List, at: usize) -> bool {
        let Some(channel) = self.get(at) else { return false };
        list.playlist.is_none_or(|playlist| channel.playlist == playlist)
            && match list.kind {
                Kind::All => true,
                Kind::Favourites => self.is_favourite(at),
                Kind::Category(category) => self.counted(channel, list.playlist) == Some(category),
            }
    }

    fn shows(&self, list: List, at: usize) -> bool {
        self.contains(list, at) && !(self.arranged.with_guide && self.unknown[at])
    }

    /// The places of a list's channels, in order.
    pub fn members(&self, list: List) -> Vec<usize> {
        let mut members: Vec<usize> = (0..self.len()).filter(|at| self.shows(list, *at)).collect();
        if self.arranged.channels_by_name {
            members.sort_unstable_by_key(|at| self.order(*at));
        }
        members
    }

    /// The list a channel belongs in when it isn't in the one it was being looked for in: its category, in
    /// its own playlist if that was in just one.
    pub fn home(&self, at: usize, from: List) -> List {
        let Some(channel) = self.get(at) else { return List::ALL };
        let playlist = from.playlist.map(|_| channel.playlist);
        List { playlist, kind: self.counted(channel, playlist).map_or(Kind::All, Kind::Category) }
    }

    /// The playlists to choose from, with how many channels each has. None if there's only one.
    pub fn playlists(&self) -> Vec<(Option<i64>, usize)> {
        if self.lineup.playlists.len() < 2 {
            return Vec::new();
        }
        let of = |playlist| {
            let list = List { playlist, kind: Kind::All };
            (playlist, (0..self.len()).filter(|at| self.shows(list, *at)).count())
        };
        std::iter::once(None).chain(self.lineup.playlists.iter().map(|(id, _)| Some(*id))).map(of).collect()
    }

    /// The lists there are to choose from in a playlist, or in all of them, with how many channels each has.
    pub fn lists(&self, playlist: Option<i64>) -> Vec<(List, usize)> {
        let all = List { playlist, kind: Kind::All };
        let (mut favourites, mut count, mut categories) = (0, 0, vec![0; self.lineup.categories.len()]);
        for at in (0..self.len()).filter(|at| self.shows(all, *at)) {
            count += 1;
            favourites += usize::from(self.favourite[at]);
            if let Some(category) = self.counted(&self.lineup.channels[at], playlist) {
                categories[category] += 1;
            }
        }
        // Categories without channels are left out.
        let mut categories: Vec<_> = categories.into_iter().enumerate().filter(|(_, count)| *count > 0).collect();
        if self.arranged.categories_by_name {
            categories.sort_by_cached_key(|(i, _)| by_name(&self.lineup.categories[*i].name));
        }
        let of = |(i, count)| (List { playlist, kind: Kind::Category(i) }, count);
        let first = [(List { playlist, kind: Kind::Favourites }, favourites), (all, count)];
        first.into_iter().chain(categories.into_iter().map(of)).collect()
    }

    pub fn name(&self, list: List) -> &str {
        match list.kind {
            Kind::All => "All channels",
            Kind::Favourites => "Favourites",
            Kind::Category(category) => self.lineup.categories.get(category).map_or("", |c| c.name.trim()),
        }
    }

    /// Which playlist a list is from, if there's more than one and it isn't from them all.
    pub fn from(&self, list: List) -> Option<&str> {
        self.playlist(list.playlist?)
    }

    /// The same list in another playlist, or all of its channels if it has nothing like it.
    pub fn switch(&self, list: List, playlist: Option<i64>) -> List {
        let name = if matches!(list.kind, Kind::Category(_)) { self.name(list) } else { "" };
        self.read(&words(List { playlist, ..list }, name))
    }

    /// A list in words that still mean something when the playlists have been refreshed.
    pub fn write(&self, list: List) -> String {
        words(list, self.name(list))
    }

    /// The list in those words, if it's still there and has any channels.
    pub fn read(&self, text: &str) -> List {
        let mut parts = text.splitn(3, '\t');
        let kind = parts.next().unwrap_or_default();
        let playlist = parts.next().and_then(|id| id.parse().ok()).filter(|id| self.has_playlist(*id));
        let kind = match (kind, parts.next()) {
            ("favourites", _) => Some(Kind::Favourites),
            ("category", Some(name)) => {
                let name = name.trim().to_lowercase();
                let same = |c: &store::Category| {
                    playlist.is_none_or(|id| c.playlist == id) && c.name.trim().to_lowercase() == name
                };
                self.lineup.categories.iter().position(same).map(Kind::Category)
            }
            _ => None,
        };
        let any = |list: &List| (0..self.len()).any(|at| self.shows(*list, at));
        let found = kind.map(|kind| List { playlist, kind }).filter(any);
        found.or(Some(List { playlist, kind: Kind::All }).filter(any)).unwrap_or(List::ALL)
    }
}

fn words(List { playlist, kind }: List, name: &str) -> String {
    let playlist = playlist.unwrap_or(0);
    match kind {
        Kind::All => format!("all\t{playlist}"),
        Kind::Favourites => format!("favourites\t{playlist}"),
        Kind::Category(_) => format!("category\t{playlist}\t{name}"),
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
            logo: None,
            source: stream::http::Source::new(format!("http://h/{name}")),
        }
    }

    pub fn lineup() -> Lineup {
        let category = |playlist, name: &str| Category { playlist, name: name.into() };
        Lineup {
            hidden: 0,
            playlists: vec![(1, "One".into()), (2, "Two".into())],
            categories: vec![category(1, "News"), category(1, "Empty"), category(1, "Sport"), category(2, "All")],
            channels: vec![
                channel(1, "a", Some(1), 0),
                channel(1, "b", Some(2), 0),
                channel(1, "c", Some(12), 2),
                channel(1, "d", Some(120), 2),
                channel(2, "e", Some(1), 3),
                channel(2, "f", Some(2), 3),
            ],
            connections: HashMap::new(),
        }
    }

    /// A category of every playlist's.
    pub fn category(at: usize) -> List {
        List { playlist: None, kind: Kind::Category(at) }
    }

    fn named(channels: &Channels, playlist: Option<i64>) -> Vec<(String, usize)> {
        channels.lists(playlist).into_iter().map(|(list, n)| (channels.name(list).to_owned(), n)).collect()
    }

    fn is<const N: usize>(expected: [(&str, usize); N]) -> Vec<(String, usize)> {
        expected.into_iter().map(|(name, count)| (name.to_owned(), count)).collect()
    }

    #[test]
    fn lists_have_favourites_first_and_no_empty_categories() {
        let mut channels = Channels::new(lineup(), Vec::new());
        channels.set_favourite(4, true);
        let all = [("Favourites", 1), ("All channels", 6), ("News", 2), ("Sport", 2), ("All", 2)];
        assert_eq!(named(&channels, None), is(all));
        // One playlist has only its own.
        assert_eq!(named(&channels, Some(2)), is([("Favourites", 1), ("All channels", 2), ("All", 2)]));
        assert_eq!(channels.playlists(), [(None, 6), (Some(1), 4), (Some(2), 2)]);
        assert_eq!((channels.members(category(2)), channels.from(category(2))), (vec![2, 3], None));
        // A channel from elsewhere has its own playlist's category if it was being looked for in one.
        assert_eq!(channels.home(3, List::ALL), category(2));
        let home = channels.home(4, List { playlist: Some(1), kind: Kind::All });
        assert_eq!((home, channels.from(home)), (List { playlist: Some(2), kind: Kind::Category(3) }, Some("Two")));
        let mut one = lineup();
        one.playlists.pop();
        assert!(Channels::new(one, Vec::new()).playlists().is_empty());
    }

    #[test]
    fn categories_with_the_same_name_are_one_unless_its_one_playlist() {
        let mut both = lineup();
        both.categories[3].name = " sport".into();
        let channels = Channels::new(both, Vec::new());
        assert_eq!(named(&channels, None)[2..], is([("News", 2), ("Sport", 4)]));
        assert_eq!(channels.members(category(2)), [2, 3, 4, 5]);
        // The same list, whichever playlist that's changed to.
        let two = channels.switch(category(2), Some(2));
        assert_eq!((two, channels.members(two)), (List { playlist: Some(2), kind: Kind::Category(3) }, vec![4, 5]));
        assert_eq!(channels.switch(two, None), category(2));
        assert_eq!(channels.switch(category(0), Some(2)), List { playlist: Some(2), kind: Kind::All });
    }

    #[test]
    fn lists_can_be_in_order_of_name_and_leave_out_what_has_no_guide() {
        let mut new = lineup();
        for (channel, name) in new.channels.iter_mut().zip(["Sky 10", "sky 9", "Dave", "BBC", "ITV", "Quest"]) {
            channel.name = name.into();
        }
        let mut channels = Channels::new(new, Vec::new());
        let arranged = Arranged { categories_by_name: true, channels_by_name: true, with_guide: false };
        channels.arrange(arranged);
        assert_eq!(channels.members(List::ALL), [3, 2, 4, 5, 1, 0]);
        assert_eq!(named(&channels, None)[2..], is([("All", 2), ("News", 2), ("Sport", 2)]));
        assert_eq!(channels.arranged(), Arranged::read(&arranged.write()));

        // Until it's known what has programmes, and for a playlist with no guide, nothing's left out.
        channels.arrange(Arranged { with_guide: true, ..Arranged::default() });
        assert_eq!(channels.members(List::ALL).len(), 6);
        channels.set_known([(1, "a".to_owned()), (1, "c".to_owned())].into());
        assert_eq!(channels.members(List::ALL), [0, 2, 4, 5]);
        assert_eq!(named(&channels, Some(1)), is([("Favourites", 0), ("All channels", 2), ("News", 1), ("Sport", 1)]));
        assert!(channels.contains(category(0), 1));
    }

    #[test]
    fn a_list_is_found_again_in_a_new_lineup() {
        let mut channels = Channels::new(lineup(), Vec::new());
        let sport = channels.write(category(2));
        let mut new = lineup();
        new.categories.remove(1);
        new.channels.iter_mut().for_each(|c| c.category = c.category.map(|i| if i > 1 { i - 1 } else { i }));
        channels.set_lineup(new);
        assert_eq!(channels.read(&sport), category(1));
        let of = |playlist, kind| List { playlist: Some(playlist), kind };
        for list in [List::ALL, category(0), of(2, Kind::All), of(1, Kind::Category(0))] {
            assert_eq!(channels.read(&channels.write(list)), list);
        }
        // Nothing in it, or gone.
        for text in ["favourites\t0", "all\t9", "category\t0\tGone", "nonsense"] {
            assert_eq!(channels.read(text), List::ALL);
        }
        assert_eq!(channels.read("category\t1\tGone"), of(1, Kind::All));
        // As earlier versions wrote them.
        assert_eq!(channels.read("playlist\t2"), of(2, Kind::All));
        assert_eq!((channels.read("all"), channels.read("category\t1\tNews")), (List::ALL, of(1, Kind::Category(0))));
    }

    #[test]
    fn favourites_are_still_known_when_an_id_changes() {
        let mut channels = Channels::new(lineup(), vec![Mark { playlist: 1, id: "old".into(), name: "b".into() }]);
        assert_eq!(channels.members(List { playlist: None, kind: Kind::Favourites }), [1]);
        channels.set_favourite(3, true);
        channels.set_favourite(1, false);
        assert_eq!(channels.members(List { playlist: None, kind: Kind::Favourites }), [3]);
        assert!(channels.is_favourite(3) && !channels.is_favourite(1));
    }

    #[test]
    fn a_channel_is_remembered_by_name_and_all() {
        let mark = Mark { playlist: 3, id: "x y".into(), name: "BBC\tOne".into() };
        assert_eq!(Mark::read(&mark.write()), Some(mark));
        assert_eq!(Mark::read("nonsense"), None);
    }
}
