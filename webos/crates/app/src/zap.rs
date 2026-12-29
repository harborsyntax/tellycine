//! What the remote does: which channel to change to and when, and what to show meanwhile. It knows
//! nothing of the TV, so it can be tested with made-up times.

use platform::keys::Key;
use std::time::{Duration, Instant};
use store::{Channel, Lineup};

/// Presses closer together than this are someone passing channels by, so only the banner follows.
const QUICK: Duration = Duration::from_millis(500);
/// How long after the last of them the channel opens. Pressed quickly, they're 0.2 to 0.3 seconds apart.
const SETTLE: Duration = Duration::from_millis(400);
/// How long after the last number key a channel opens, unless its number can't be any longer.
const TYPING: Duration = Duration::from_millis(1800);
/// How long the banner stays: after a key, and after the picture appears if that's later.
const BANNER: Duration = Duration::from_secs(4);
const AFTER_PICTURE: Duration = Duration::from_secs(3);
const FADE: Duration = Duration::from_millis(200);
/// How long there is to press Back again to leave, and how long other messages stay.
const MESSAGE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open the current channel.
    Open,
    Leave,
}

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

pub struct Zap {
    lineup: Lineup,
    numbers: Vec<Option<i64>>,
    /// The first channel of each category that has any, in the categories' order.
    firsts: Vec<(usize, usize)>,
    /// The channel in the banner, which is open or about to be, and its place in the lineup.
    current: Option<Channel>,
    at: usize,
    /// The channel that's open.
    open: Option<Mark>,
    previous: Option<Mark>,
    moved: Option<Instant>,
    /// When to open the current channel.
    due: Option<Instant>,
    typed: String,
    typed_at: Instant,
    message: Option<(String, Instant)>,
    back: Option<Instant>,
    /// When the banner appeared, and since when there's been a picture.
    banner: Option<Instant>,
    picture: Option<Instant>,
}

impl Zap {
    pub fn new(now: Instant) -> Zap {
        Zap {
            lineup: Lineup::default(),
            numbers: Vec::new(),
            firsts: Vec::new(),
            current: None,
            at: 0,
            open: None,
            previous: None,
            moved: None,
            due: None,
            typed: String::new(),
            typed_at: now,
            message: None,
            back: None,
            banner: None,
            picture: None,
        }
    }

    /// Takes a new lineup, and stays on the same channel.
    pub fn set_lineup(&mut self, lineup: Lineup) {
        self.lineup = lineup;
        let channels = &self.lineup.channels;
        // Playlists without numbers of their own are numbered in order.
        self.numbers = Vec::with_capacity(channels.len());
        for playlist in channels.chunk_by(|a, b| a.playlist == b.playlist) {
            let own = playlist.iter().any(|c| c.number.is_some());
            self.numbers.extend((1..).zip(playlist).map(|(i, c)| if own { c.number } else { Some(i) }));
        }
        let mut firsts = vec![None; self.lineup.categories.len()];
        for (i, category) in channels.iter().enumerate().filter_map(|(i, c)| Some((i, c.category?))) {
            firsts[category].get_or_insert(i);
        }
        self.firsts = firsts.into_iter().enumerate().filter_map(|(c, first)| Some((c, first?))).collect();
        if let Some(mark) = self.current.as_ref().map(Mark::of) {
            match self.find(&mark) {
                Some(at) => (self.at, self.current) = (at, Some(self.lineup.channels[at].clone())),
                // Gone from the playlist, but still playing. Up and down carry on from about there.
                None => {
                    self.at = self.at.min(self.lineup.channels.len().saturating_sub(1));
                    self.current.iter_mut().for_each(|c| c.category = None);
                }
            }
        }
    }

    pub fn current(&self) -> Option<&Channel> {
        self.current.as_ref()
    }

    pub fn number(&self) -> Option<i64> {
        let listed = self.lineup.channels.get(self.at)?.id == self.current.as_ref()?.id;
        self.numbers[self.at].filter(|_| listed)
    }

    pub fn category(&self) -> Option<&str> {
        let category = self.current.as_ref()?.category?;
        Some(&self.lineup.categories.get(category)?.name)
    }

    /// The current channel's playlist, if there's more than one.
    pub fn playlist(&self) -> Option<&str> {
        let playlist = self.current.as_ref()?.playlist;
        let found = self.lineup.playlists.iter().find(|(id, _)| *id == playlist)?;
        (self.lineup.playlists.len() > 1).then_some(&found.1)
    }

    pub fn previous(&self) -> Option<&Mark> {
        self.previous.as_ref()
    }

    pub fn set_previous(&mut self, previous: Option<Mark>) {
        self.previous = previous;
    }

    /// The channel, by its name in the playlist's own terms, or failing that by what it's called.
    fn find(&self, mark: &Mark) -> Option<usize> {
        let of = |same: &dyn Fn(&Channel) -> bool| {
            self.lineup.channels.iter().position(|c| c.playlist == mark.playlist && same(c))
        };
        of(&|c| c.id == mark.id).or_else(|| of(&|c| c.name == mark.name))
    }

    /// Opens the channel from last time, or the first.
    pub fn begin(&mut self, last: Option<&Mark>, now: Instant) -> Option<Action> {
        let at = last.and_then(|mark| self.find(mark)).unwrap_or(0);
        self.go(at, now)
    }

    /// Moves to a channel and opens it now.
    fn go(&mut self, at: usize, now: Instant) -> Option<Action> {
        self.show(at, now)?;
        self.open(now)
    }

    /// Moves the banner to a channel.
    fn show(&mut self, at: usize, now: Instant) -> Option<()> {
        self.current = Some(self.lineup.channels.get(at)?.clone());
        self.at = at;
        self.banner = Some(now);
        self.picture = None;
        self.typed.clear();
        self.message = None;
        Some(())
    }

    fn open(&mut self, now: Instant) -> Option<Action> {
        self.due = None;
        let mark = Mark::of(self.current.as_ref()?);
        if self.open.as_ref() == Some(&mark) {
            // Back where it started, with the picture still there.
            self.picture = Some(now);
            return None;
        }
        self.previous = self.open.replace(mark).or(self.previous.take());
        Some(Action::Open)
    }

    /// Moves to a channel, opening it now or once the presses stop.
    fn step(&mut self, at: usize, repeat: bool, now: Instant) -> Option<Action> {
        let quick = repeat || self.moved.is_some_and(|last| now - last < QUICK);
        self.moved = Some(now);
        if !quick {
            return self.go(at, now);
        }
        self.show(at, now)?;
        self.due = Some(now + SETTLE);
        None
    }

    fn next_category(&self, forwards: bool) -> Option<usize> {
        let here = self.current.as_ref().and_then(|c| c.category);
        let later = |(category, _): &&(usize, usize)| here.is_none_or(|here| *category > here);
        let earlier = |(category, _): &&(usize, usize)| here.is_none_or(|here| *category < here);
        let next = if forwards {
            self.firsts.iter().find(later).or(self.firsts.first())
        } else {
            self.firsts.iter().rev().find(earlier).or(self.firsts.last())
        };
        next.map(|(_, first)| *first)
    }

    /// The channel with this number: in this playlist first, then in the others.
    fn numbered(&self, number: i64) -> Option<usize> {
        let here = self.current.as_ref().map(|c| c.playlist);
        let mut others = None;
        for (i, _) in self.numbers.iter().enumerate().filter(|(_, n)| **n == Some(number)) {
            if Some(self.lineup.channels[i].playlist) == here {
                return Some(i);
            }
            others.get_or_insert(i);
        }
        others
    }

    fn typed_number(&self) -> Option<usize> {
        self.numbered(self.typed.parse().ok()?)
    }

    fn enter(&mut self, now: Instant) -> Option<Action> {
        match self.typed_number() {
            Some(at) => self.go(at, now),
            None => {
                self.message = Some((format!("There's no channel {}", self.typed), now + MESSAGE));
                self.typed.clear();
                None
            }
        }
    }

    pub fn key(&mut self, key: Key, repeat: bool, now: Instant) -> Option<Action> {
        let count = self.lineup.channels.len();
        if key != Key::Back {
            self.back = None;
        }
        match key {
            Key::ChannelUp | Key::Up if count > 0 => self.step((self.at + 1) % count, repeat, now),
            Key::ChannelDown | Key::Down if count > 0 => self.step((self.at + count - 1) % count, repeat, now),
            Key::Left | Key::Right => {
                let at = self.next_category(key == Key::Right)?;
                self.step(at, repeat, now)
            }
            Key::Digit(digit) if !repeat => {
                self.message = None;
                self.typed.push(char::from(b'0' + digit));
                self.typed_at = now;
                let typed: i64 = self.typed.parse().unwrap_or(0);
                let longer =
                    |n: &i64| std::iter::successors(Some(n / 10), |n| Some(n / 10)).take(18).any(|n| n == typed);
                let more = if typed == 0 { self.typed.len() < 4 } else { self.numbers.iter().flatten().any(longer) };
                if more { None } else { self.enter(now) }
            }
            Key::Ok if !self.typed.is_empty() => self.enter(now),
            Key::Ok if !repeat => {
                if self.due.is_some() {
                    return self.open(now);
                }
                self.banner = if self.banner_shown(now) { None } else { Some(now) };
                None
            }
            Key::Blue if !repeat => {
                let at = self.find(self.previous.as_ref()?)?;
                self.go(at, now)
            }
            Key::Back if !repeat => {
                if !self.typed.is_empty() {
                    self.typed.clear();
                } else if self.banner_shown(now) {
                    self.banner = None;
                } else if self.back.is_some_and(|last| now - last < MESSAGE) {
                    return Some(Action::Leave);
                } else {
                    self.back = Some(now);
                    self.message = Some(("Press Back again to leave Tellycine".into(), now + MESSAGE));
                }
                None
            }
            _ => None,
        }
    }

    /// Does what's due by now.
    pub fn tick(&mut self, now: Instant) -> Option<Action> {
        if self.message.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.message = None;
        }
        if self.banner_ends().is_some_and(|ends| now >= ends + FADE) {
            self.banner = None;
        }
        if !self.typed.is_empty() && now - self.typed_at >= TYPING {
            return self.enter(now);
        }
        if self.due.is_some_and(|due| now >= due) {
            return self.open(now);
        }
        None
    }

    /// There's a picture. If there wasn't, the banner stays a little longer.
    pub fn picture(&mut self, now: Instant) {
        // One that's just been passed by isn't what the banner's about.
        if self.due.is_none() {
            self.picture = Some(now);
        }
    }

    /// The picture has gone, which the banner explains until it's back.
    pub fn trouble(&mut self, now: Instant) {
        self.banner.get_or_insert(now);
        self.picture = None;
    }

    fn banner_ends(&self) -> Option<Instant> {
        Some((self.banner? + BANNER).max(self.picture? + AFTER_PICTURE))
    }

    fn banner_shown(&self, now: Instant) -> bool {
        self.opacity(now) > 0.0
    }

    /// How solid the banner is, from 0 for hidden to 1.
    pub fn opacity(&self, now: Instant) -> f32 {
        match (self.banner, self.banner_ends()) {
            (None, _) => 0.0,
            (_, None) => 1.0,
            (_, Some(ends)) if now < ends => 1.0,
            (_, Some(ends)) => 1.0 - ((now - ends).as_secs_f32() / FADE.as_secs_f32()).min(1.0),
        }
    }

    /// What's been typed so far, and the channel it is.
    pub fn typed(&self) -> Option<(&str, Option<&str>)> {
        let name = || Some(self.lineup.channels[self.typed_number()?].name.as_str());
        (!self.typed.is_empty()).then(|| (self.typed.as_str(), name()))
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_ref().map(|(text, _)| text.as_str())
    }

    /// When something next changes by itself.
    pub fn wakes(&self) -> Option<Instant> {
        let typing = (!self.typed.is_empty()).then(|| self.typed_at + TYPING);
        let banner = self.banner.and(self.banner_ends());
        [self.due, typing, banner, self.message.as_ref().map(|(_, until)| *until)].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use store::Category;

    fn channel(playlist: i64, name: &str, number: Option<i64>, category: usize) -> Channel {
        Channel {
            playlist,
            id: format!("id {name}"),
            name: name.into(),
            number,
            category: Some(category),
            source: stream::http::Source::new(format!("http://h/{name}")),
        }
    }

    fn lineup() -> Lineup {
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

    struct Try {
        zap: Zap,
        start: Instant,
        opened: Vec<String>,
    }

    impl Try {
        fn new() -> Try {
            let start = Instant::now();
            let mut zap = Zap::new(start);
            zap.set_lineup(lineup());
            let mut new = Try { zap, start, opened: Vec::new() };
            let action = new.zap.begin(None, start);
            new.did(action);
            new
        }

        fn did(&mut self, action: Option<Action>) -> Option<Action> {
            if action == Some(Action::Open) {
                self.opened.push(self.zap.current().unwrap().name.clone());
            }
            action
        }

        fn at(&self, ms: u64) -> Instant {
            self.start + Duration::from_millis(ms)
        }

        /// Presses a key at a time, after everything that was due before it.
        fn key(&mut self, ms: u64, key: Key) -> Option<Action> {
            self.until(ms);
            let action = self.zap.key(key, false, self.at(ms));
            self.did(action)
        }

        fn until(&mut self, ms: u64) {
            while let Some(wakes) = self.zap.wakes().filter(|w| *w <= self.at(ms)) {
                let action = self.zap.tick(wakes);
                self.did(action);
                if self.zap.wakes() == Some(wakes) {
                    break;
                }
            }
            let action = self.zap.tick(self.at(ms));
            self.did(action);
        }

        fn name(&self) -> &str {
            &self.zap.current().unwrap().name
        }
    }

    #[test]
    fn one_press_opens_at_once_and_quick_ones_open_only_the_last() {
        let mut t = Try::new();
        t.key(1000, Key::ChannelUp);
        assert_eq!(t.opened, ["a", "b"]);
        t.key(1290, Key::ChannelUp);
        t.key(1580, Key::Up);
        assert_eq!((t.name(), t.opened.len()), ("d", 2));
        t.until(1970);
        assert_eq!(t.opened.len(), 2);
        t.until(1980);
        assert_eq!(t.opened, ["a", "b", "d"]);
        // Down from the first is the last.
        for (i, ms) in [3000, 4000, 5000, 6000].into_iter().enumerate() {
            t.key(ms, Key::ChannelDown);
            assert_eq!(t.opened.len(), 4 + i);
        }
        assert_eq!(t.name(), "f");
    }

    #[test]
    fn holding_a_key_opens_the_channel_it_stops_on() {
        let mut t = Try::new();
        t.key(1000, Key::ChannelUp);
        for ms in (1500..2000).step_by(100) {
            let now = t.at(ms);
            assert_eq!(t.zap.key(Key::ChannelUp, true, now), None);
        }
        t.until(3000);
        assert_eq!(t.opened, ["a", "b", "a"]);
    }

    #[test]
    fn going_past_and_back_doesnt_reopen_the_channel() {
        let mut t = Try::new();
        t.key(1000, Key::Up);
        t.key(1100, Key::Up);
        t.key(1200, Key::Down);
        t.until(2000);
        assert_eq!((t.name(), t.opened.len()), ("b", 2));
        assert_eq!(t.zap.previous().unwrap().name, "a");
    }

    #[test]
    fn numbers_open_once_they_cant_be_longer() {
        let mut t = Try::new();
        t.key(1000, Key::Digit(2));
        assert_eq!(t.opened, ["a", "b"]);
        // 1 could be 12 or 120, so it waits.
        t.key(2000, Key::Digit(1));
        assert_eq!(t.zap.typed(), Some(("1", Some("a"))));
        t.until(3700);
        assert_eq!(t.opened.len(), 2);
        t.until(3800);
        assert_eq!(t.opened, ["a", "b", "a"]);
        t.key(5000, Key::Digit(1));
        t.key(5500, Key::Digit(2));
        t.key(5900, Key::Ok);
        assert_eq!((t.name(), t.opened.len()), ("c", 4));
        assert_eq!(t.zap.typed(), None);
        t.key(7000, Key::Digit(9));
        assert_eq!(t.zap.message(), Some("There's no channel 9"));
        t.until(9000);
        assert_eq!((t.zap.message(), t.opened.len()), (None, 4));
        // Leading zeros are for remotes that need three digits.
        for (ms, digit) in [(10_000, 0), (10_100, 0), (10_200, 2)] {
            t.key(ms, Key::Digit(digit));
        }
        assert_eq!(t.name(), "b");
    }

    #[test]
    fn numbers_are_looked_for_in_the_same_playlist_first() {
        let mut t = Try::new();
        t.key(1000, Key::ChannelDown);
        assert_eq!((t.name(), t.zap.number()), ("f", Some(2)));
        assert_eq!((t.zap.playlist(), t.zap.category()), (Some("Two"), Some("All")));
        t.key(2000, Key::Digit(1));
        t.key(2100, Key::Ok);
        assert_eq!(t.name(), "e");
        t.key(3000, Key::Digit(1));
        t.key(3100, Key::Digit(2));
        t.until(6000);
        assert_eq!(t.name(), "c");
    }

    #[test]
    fn left_and_right_go_to_the_next_category_with_channels() {
        let mut t = Try::new();
        for (ms, key, name) in [
            (1000, Key::Right, "c"),
            (2000, Key::Right, "e"),
            (3000, Key::Right, "a"),
            (4000, Key::Left, "e"),
            (5000, Key::Left, "c"),
        ] {
            t.key(ms, key);
            assert_eq!(t.name(), name);
        }
    }

    #[test]
    fn blue_goes_between_two_channels() {
        let mut t = Try::new();
        assert_eq!(t.key(500, Key::Blue), None);
        t.key(1000, Key::Right);
        t.key(2000, Key::Blue);
        t.key(3000, Key::Blue);
        assert_eq!(t.opened, ["a", "c", "a", "c"]);
    }

    #[test]
    fn the_banner_waits_for_the_picture_then_goes() {
        let mut t = Try::new();
        t.key(1000, Key::Up);
        assert_eq!(t.zap.opacity(t.at(30_000)), 1.0);
        t.zap.picture(t.at(2000));
        assert_eq!(t.zap.opacity(t.at(4999)), 1.0);
        let fading = t.zap.opacity(t.at(5100));
        assert!((0.4..0.6).contains(&fading), "{fading}");
        assert_eq!(t.zap.opacity(t.at(5200)), 0.0);
        // It's back while there's trouble.
        t.zap.trouble(t.at(9000));
        assert_eq!(t.zap.opacity(t.at(20_000)), 1.0);
        t.zap.picture(t.at(21_000));
        assert_eq!(t.zap.opacity(t.at(25_000)), 0.0);
        t.until(25_000);
        assert_eq!(t.zap.wakes(), None);
        // OK shows and hides it.
        t.key(30_000, Key::Ok);
        assert_eq!(t.zap.opacity(t.at(30_100)), 1.0);
        t.key(31_000, Key::Ok);
        assert_eq!(t.zap.opacity(t.at(31_000)), 0.0);
    }

    #[test]
    fn back_closes_whats_open_and_twice_leaves() {
        let mut t = Try::new();
        t.zap.picture(t.at(500));
        assert_eq!(t.key(1000, Key::Back), None);
        assert_eq!(t.zap.opacity(t.at(1000)), 0.0);
        assert_eq!(t.key(2000, Key::Back), None);
        assert!(t.zap.message().is_some());
        // Too late, so it asks again.
        assert_eq!(t.key(5000, Key::Back), None);
        assert_eq!(t.key(6000, Key::Back), Some(Action::Leave));
        assert_eq!(t.key(7000, Key::Digit(1)), None);
        t.key(7100, Key::Back);
        assert_eq!(t.zap.typed(), None);
    }

    #[test]
    fn a_refreshed_playlist_keeps_the_channel() {
        let mut t = Try::new();
        t.key(1000, Key::Right);
        let mut new = lineup();
        new.channels.remove(0);
        // As its address had a new code in it, which M3U channels are known by.
        new.channels[1].id = "new".into();
        t.zap.set_lineup(new.clone());
        assert_eq!((t.name(), t.zap.number()), ("c", Some(12)));
        t.key(2000, Key::Up);
        assert_eq!(t.name(), "d");
        // Gone altogether, it plays on.
        new.channels.remove(2);
        t.zap.set_lineup(new);
        assert_eq!((t.name(), t.zap.number(), t.zap.category()), ("d", None, None));
        t.zap.set_lineup(Lineup::default());
        assert_eq!((t.name(), t.zap.number()), ("d", None));
        assert_eq!(t.key(3000, Key::Up), None);
    }

    #[test]
    fn a_channel_is_remembered_by_name_and_all() {
        let mark = Mark { playlist: 3, id: "x y".into(), name: "BBC\tOne".into() };
        assert_eq!(Mark::read(&mark.write()), Some(mark));
        assert_eq!(Mark::read("nonsense"), None);
        let mut zap = Zap::new(Instant::now());
        zap.set_lineup(lineup());
        let last = Mark { playlist: 2, id: "gone".into(), name: "f".into() };
        assert_eq!(zap.begin(Some(&last), Instant::now()), Some(Action::Open));
        assert_eq!(zap.current().unwrap().name, "f");
    }
}
