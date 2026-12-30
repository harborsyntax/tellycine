//! What the remote does while watching: which channel to change to and when, and what to show
//! meanwhile. It knows nothing of the TV, so it can be tested with made-up times.

use crate::browse::View;
use crate::channels::{Arranged, Channels, Known, List, Mark};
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
/// Long ones stay for this long a letter.
const LETTER: Duration = Duration::from_millis(65);

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open the current channel.
    Open,
    /// Open the channel list or the guide.
    Browse(View),
    /// Go to the channel that's been typed, in the list or guide that's open.
    Jump(usize),
    Leave,
}

pub struct Zap {
    pub channels: Channels,
    /// What CH+ and CH− go through, and its channels' places.
    list: List,
    members: Vec<usize>,
    /// The channel list or the guide is open, so typed numbers are for that.
    pub browsing: bool,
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
    pub fn new(channels: Channels, now: Instant) -> Zap {
        Zap {
            members: channels.members(List::ALL),
            channels,
            list: List::ALL,
            browsing: false,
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

    /// Takes a new lineup, and stays on the same channel in the same list.
    pub fn set_lineup(&mut self, lineup: Lineup) {
        let list = self.channels.write(self.list);
        self.channels.set_lineup(lineup);
        if let Some(mark) = self.current.as_ref().map(Mark::of) {
            match self.channels.find(&mark) {
                Some(at) => (self.at, self.current) = (at, self.channels.get(at).cloned()),
                // Gone from the playlist, but still playing. Up and down carry on from about there.
                None => {
                    self.at = self.at.min(self.channels.len().saturating_sub(1));
                    self.current.iter_mut().for_each(|c| c.category = None);
                }
            }
        }
        self.previous.take_if(|mark| !self.channels.has_playlist(mark.playlist));
        self.set_list(self.channels.read(&list));
    }

    /// Whether the current channel's playlist has been removed.
    pub fn is_orphan(&self) -> bool {
        self.current.as_ref().is_some_and(|c| !self.channels.has_playlist(c.playlist))
    }

    /// Lets go of the current channel, so that `begin` can start again.
    pub fn forget(&mut self) {
        (self.current, self.open, self.due, self.banner, self.at) = (None, None, None, None, 0);
    }

    pub fn list(&self) -> List {
        self.list
    }

    pub fn set_list(&mut self, list: List) {
        self.list = list;
        self.members = self.channels.members(list);
    }

    pub fn set_favourite(&mut self, at: usize, on: bool) {
        self.channels.set_favourite(at, on);
        self.set_list(self.list);
    }

    /// Sorts and filters the lists.
    pub fn arrange(&mut self, arranged: Arranged) {
        self.channels.arrange(arranged);
        self.set_list(self.list);
    }

    /// Takes which channels have programmes.
    pub fn set_known(&mut self, known: Known) {
        self.channels.set_known(known);
        self.set_list(self.list);
    }

    /// How many of the list's channels come before the current one, and how many up to it. They're the
    /// same if it isn't in the list.
    fn place(&self) -> (usize, usize) {
        let order = |at: &usize| self.channels.order(*at);
        let here = order(&self.at);
        (self.members.partition_point(|at| order(at) < here), self.members.partition_point(|at| order(at) <= here))
    }

    pub fn current(&self) -> Option<&Channel> {
        self.current.as_ref()
    }

    /// The current channel's place in the lineup, if it's still there.
    pub fn at(&self) -> Option<usize> {
        (self.channels.get(self.at)?.id == self.current.as_ref()?.id).then_some(self.at)
    }

    pub fn number(&self) -> Option<i64> {
        self.channels.number(self.at()?)
    }

    /// The channels next to this one in the list, nearest first.
    pub fn neighbours(&self, each_way: usize) -> impl Iterator<Item = &Channel> {
        let (count, (before, next)) = (self.members.len(), self.place());
        let ways =
            (0..each_way.min(count)).flat_map(move |i| [(next + i) % count, (before + count - 1 - i % count) % count]);
        ways.filter_map(|i| self.channels.get(self.members[i]))
    }

    pub fn previous(&self) -> Option<&Mark> {
        self.previous.as_ref()
    }

    pub fn set_previous(&mut self, previous: Option<Mark>) {
        self.previous = previous;
    }

    /// Opens the channel from last time, or the first.
    pub fn begin(&mut self, last: Option<&Mark>, now: Instant) -> Option<Action> {
        let at = last.and_then(|mark| self.channels.find(mark)).unwrap_or(0);
        self.go(at, now)
    }

    /// Moves to a channel and opens it now. If it isn't in the list, the list becomes its category.
    fn go(&mut self, at: usize, now: Instant) -> Option<Action> {
        self.show(at, now)?;
        if !self.channels.contains(self.list, at) {
            self.set_list(self.channels.home(at, self.list));
        }
        self.open(now)
    }

    /// Watches a channel chosen from a list.
    pub fn watch(&mut self, at: usize, list: List, now: Instant) -> Option<Action> {
        self.set_list(list);
        self.go(at, now)
    }

    /// Moves the banner to a channel.
    fn show(&mut self, at: usize, now: Instant) -> Option<()> {
        self.current = Some(self.channels.get(at)?.clone());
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

    /// Moves to the next channel in the list, or the one before, opening it now or once the presses
    /// stop.
    fn step(&mut self, forwards: bool, repeat: bool, now: Instant) -> Option<Action> {
        // Works from a channel that isn't in the list too.
        let (before, after) = self.place();
        let next = if forwards {
            self.members.get(after).or(self.members.first())
        } else {
            self.members[..before].last().or(self.members.last())
        };
        let at = *next?;
        let quick = repeat || self.moved.is_some_and(|last| now - last < QUICK);
        self.moved = Some(now);
        if !quick {
            return self.go(at, now);
        }
        self.show(at, now)?;
        self.due = Some(now + SETTLE);
        None
    }

    /// The channel with this number: in this playlist first, then in the others.
    fn numbered(&self, number: i64) -> Option<usize> {
        let here = self.current.as_ref().map(|c| c.playlist);
        let mut others = None;
        for (i, _) in self.channels.numbers().enumerate().filter(|(_, n)| *n == Some(number)) {
            if self.channels.get(i).map(|c| c.playlist) == here {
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
            Some(at) if self.browsing => {
                self.typed.clear();
                Some(Action::Jump(at))
            }
            Some(at) => self.go(at, now),
            None => {
                self.message = Some((format!("There's no channel {}", self.typed), now + MESSAGE));
                self.typed.clear();
                None
            }
        }
    }

    /// Says something for a moment.
    pub fn say(&mut self, message: &str, now: Instant) {
        self.message = Some((message.into(), now + MESSAGE.max(LETTER * message.chars().count() as u32)));
    }

    /// Whether a key belongs to a number that's being typed.
    pub fn typing(&self, key: Key) -> bool {
        matches!(key, Key::Digit(_)) || (!self.typed.is_empty() && matches!(key, Key::Ok | Key::Back))
    }

    /// Back, with nothing left to close: leaves if it's pressed again, or held again if it was held.
    pub fn leave(&mut self, held: bool, now: Instant) -> Option<Action> {
        // Holding it again takes longer.
        let (how, long) = if held { ("Hold", 2 * MESSAGE) } else { ("Press", MESSAGE) };
        if self.back.is_some_and(|last| now - last < long) {
            return Some(Action::Leave);
        }
        self.back = Some(now);
        self.message = Some((format!("{how} Back again to leave Tellycine"), now + long));
        None
    }

    /// Forgets a number that's being typed.
    pub fn stop_typing(&mut self) {
        self.typed.clear();
    }

    pub fn key(&mut self, key: Key, repeat: bool, now: Instant) -> Option<Action> {
        if key != Key::Back {
            self.back = None;
        }
        let any = self.channels.len() > 0;
        match key {
            Key::ChannelUp | Key::Up => self.step(true, repeat, now),
            Key::ChannelDown | Key::Down => self.step(false, repeat, now),
            Key::Left if any && !repeat => Some(Action::Browse(View::List)),
            Key::Right | Key::Guide if any && !repeat => Some(Action::Browse(View::Guide)),
            Key::Digit(digit) if !repeat => {
                self.message = None;
                self.typed.push(char::from(b'0' + digit));
                self.typed_at = now;
                let typed: i64 = self.typed.parse().unwrap_or(0);
                let longer =
                    |n: i64| std::iter::successors(Some(n / 10), |n| Some(n / 10)).take(18).any(|n| n == typed);
                let more =
                    if typed == 0 { self.typed.len() < 4 } else { self.channels.numbers().flatten().any(longer) };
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
                let at = self.channels.find(self.previous.as_ref()?)?;
                self.go(at, now)
            }
            Key::Back if !repeat => {
                if !self.typed.is_empty() {
                    self.typed.clear();
                } else if self.banner_shown(now) {
                    self.banner = None;
                } else if any {
                    return Some(Action::Browse(View::Guide));
                } else {
                    return self.leave(false, now);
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
        let name = || Some(self.channels.get(self.typed_number()?)?.name.as_str());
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
    use crate::channels::Kind;
    use crate::channels::tests::{category, lineup};

    struct Try {
        zap: Zap,
        start: Instant,
        opened: Vec<String>,
    }

    impl Try {
        fn new() -> Try {
            let start = Instant::now();
            let zap = Zap::new(Channels::new(lineup(), Vec::new()), start);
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
        t.key(2000, Key::Digit(1));
        t.key(2100, Key::Ok);
        assert_eq!(t.name(), "e");
        t.key(3000, Key::Digit(1));
        t.key(3100, Key::Digit(2));
        t.until(6000);
        assert_eq!(t.name(), "c");
    }

    #[test]
    fn up_and_down_stay_in_the_list_a_channel_was_chosen_from() {
        let mut t = Try::new();
        let action = t.zap.watch(2, category(2), t.at(500));
        t.did(action);
        for (ms, key, name) in
            [(1000, Key::ChannelUp, "d"), (2000, Key::ChannelUp, "c"), (3000, Key::Down, "d"), (4000, Key::Down, "c")]
        {
            t.key(ms, key);
            assert_eq!(t.name(), name);
        }
        let near: Vec<&str> = t.zap.neighbours(1).map(|c| c.name.as_str()).collect();
        assert_eq!(near, ["d", "d"]);
        // A number from elsewhere takes the list with it.
        t.key(5000, Key::Digit(2));
        assert_eq!((t.name(), t.zap.list()), ("b", category(0)));
        t.key(6000, Key::ChannelUp);
        assert_eq!(t.name(), "a");
        // A favourite that isn't one any more is still where up and down start from.
        t.zap.set_favourite(0, true);
        t.zap.set_favourite(4, true);
        t.zap.set_list(List { playlist: None, kind: Kind::Favourites });
        t.zap.set_favourite(0, false);
        t.key(7000, Key::ChannelDown);
        assert_eq!(t.name(), "e");
    }

    #[test]
    fn the_list_and_guide_open_and_take_numbers() {
        let mut t = Try::new();
        assert_eq!(t.key(1000, Key::Left), Some(Action::Browse(View::List)));
        assert_eq!(t.key(1100, Key::Right), Some(Action::Browse(View::Guide)));
        assert_eq!(t.key(1200, Key::Guide), Some(Action::Browse(View::Guide)));
        t.zap.browsing = true;
        assert!(t.zap.typing(Key::Digit(1)) && !t.zap.typing(Key::Ok));
        assert_eq!(t.key(2000, Key::Digit(2)), Some(Action::Jump(1)));
        assert_eq!(t.key(3000, Key::Digit(1)), None);
        assert!(t.zap.typing(Key::Ok));
        assert_eq!(t.zap.tick(t.at(5000)), Some(Action::Jump(0)));
        assert_eq!(t.opened, ["a"]);
    }

    #[test]
    fn blue_goes_between_two_channels() {
        let mut t = Try::new();
        assert_eq!(t.key(500, Key::Blue), None);
        t.key(1000, Key::Down);
        t.key(2000, Key::Blue);
        t.key(3000, Key::Blue);
        assert_eq!(t.opened, ["a", "f", "a", "f"]);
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
        assert_eq!(t.key(2000, Key::Back), Some(Action::Browse(View::Guide)));
        assert_eq!(t.zap.leave(false, t.at(3000)), None);
        assert!(t.zap.message().is_some());
        // Too late, so it asks again.
        assert_eq!(t.zap.leave(false, t.at(6000)), None);
        assert_eq!(t.zap.leave(false, t.at(7000)), Some(Action::Leave));
        t.until(7000);
        assert_eq!(t.key(7000, Key::Digit(1)), None);
        t.key(7100, Key::Back);
        assert_eq!(t.zap.typed(), None);
        // Held, there's longer to do it again.
        assert_eq!(t.zap.leave(true, t.at(10_000)), None);
        assert_eq!(t.zap.message(), Some("Hold Back again to leave Tellycine"));
        assert_eq!(t.zap.leave(true, t.at(13_000)), Some(Action::Leave));
    }

    #[test]
    fn channels_change_in_the_order_theyre_listed() {
        let mut t = Try::new();
        let mut new = lineup();
        for (channel, name) in new.channels.iter_mut().zip(["m", "z", "b", "y", "a", "c"]) {
            channel.name = name.into();
        }
        t.zap.set_lineup(new);
        t.zap.arrange(Arranged { channels_by_name: true, ..Arranged::default() });
        for (ms, key, name) in [(1000, Key::ChannelUp, "y"), (2000, Key::Up, "z"), (3000, Key::Up, "a")] {
            t.key(ms, key);
            assert_eq!(t.name(), name);
        }
        let near: Vec<&str> = t.zap.neighbours(1).map(|c| c.name.as_str()).collect();
        assert_eq!(near, ["b", "z"]);
        t.key(4000, Key::Down);
        assert_eq!(t.name(), "z");
    }

    #[test]
    fn a_refreshed_playlist_keeps_the_channel() {
        let mut t = Try::new();
        let action = t.zap.watch(2, category(2), t.at(1000));
        t.did(action);
        let mut new = lineup();
        new.channels.remove(0);
        // As its address had a new code in it, which M3U channels are known by.
        new.channels[1].id = "new".into();
        t.zap.set_lineup(new.clone());
        assert_eq!((t.name(), t.zap.number(), t.zap.list()), ("c", Some(12), category(2)));
        t.key(2000, Key::Up);
        assert_eq!(t.name(), "d");
        // Gone altogether, it plays on.
        new.channels.remove(2);
        t.zap.set_lineup(new);
        assert_eq!((t.name(), t.zap.number(), t.zap.at()), ("d", None, None));
        t.zap.set_lineup(Lineup::default());
        assert_eq!((t.name(), t.zap.number()), ("d", None));
        assert_eq!(t.key(3000, Key::Up), None);
    }

    #[test]
    fn the_last_channel_is_opened_by_name_if_its_id_has_changed() {
        let mut zap = Zap::new(Channels::new(lineup(), Vec::new()), Instant::now());
        let last = Mark { playlist: 2, id: "gone".into(), name: "f".into() };
        assert_eq!(zap.begin(Some(&last), Instant::now()), Some(Action::Open));
        assert_eq!(zap.current().unwrap().name, "f");
    }
}
