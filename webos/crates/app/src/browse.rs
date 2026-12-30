//! The channel list and the guide: what the remote does in them, and where they've got to. How they
//! look is in `views`. Like `zap`, it knows nothing of the TV.

use crate::channels::{Channels, List, Mark};
use crate::guide::{Guide, Programme};
use crate::times::{HOUR, MINUTE, half_hour};
use platform::keys::Key;
use std::time::{Duration, Instant};
use store::Channel;

/// How long OK is held for a channel's options.
const HOLD: Duration = Duration::from_millis(500);
/// How long without a key before each closes. The guide would otherwise mark an OLED screen.
const LIST_CLOSES: Duration = Duration::from_secs(30);
const GUIDE_CLOSES: Duration = Duration::from_secs(5 * 60);
/// How much of the guide's day is on screen.
pub const WINDOW: i64 = 130 * MINUTE;
const SLOT: i64 = 30 * MINUTE;

/// How many rows fit on the screen.
pub const LIST_ROWS: usize = 11;
pub const GUIDE_ROWS: usize = 8;
pub const MENU_ROWS: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    List,
    Guide,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Did {
    /// Watch the channel, from this list.
    Watch(usize, List),
    /// It has closed, so the picture's all there is.
    Closed,
    /// Make the channel a favourite, or no longer one.
    Favourite(usize, bool),
    /// Play this one of the channel's sound tracks.
    Sound(usize),
    /// Show or hide the stats for nerds.
    Nerds,
    /// Open the settings, over whatever's open here.
    Settings,
    /// Back was pressed with nothing left to close.
    Back,
}

/// What it needs to know to decide anything.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub channels: &'a Channels,
    pub guide: &'a Guide,
    /// In seconds since 1970, and by the app's own clock.
    pub time: i64,
    pub now: Instant,
    /// The channel that's playing.
    pub watching: Option<usize>,
    /// Its sound tracks' names, and which of them is playing.
    pub sounds: &'a [String],
    pub sound: Option<usize>,
    /// Whether the stats for nerds are showing.
    pub nerds: bool,
    /// How many days ahead the guide goes.
    pub days: i64,
}

/// A number that glides to where it's going.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slide {
    pub at: f32,
    pub to: f32,
}

impl Slide {
    fn still(at: f32) -> Slide {
        Slide { at, to: at }
    }

    /// Moves on by so many seconds. It never lags by more than `most`, so a jump across a long list
    /// takes no longer than a page does.
    fn step(&mut self, seconds: f32, most: f32) {
        self.at = self.at.clamp(self.to - most, self.to + most);
        self.at += (self.to - self.at) * (1.0 - (-seconds / 0.055).exp());
        if (self.to - self.at).abs() < most / 2000.0 {
            self.at = self.to;
        }
    }

    fn moving(&self) -> bool {
        self.at != self.to
    }
}

/// Where a list has to start so that `at` is on screen, with a row to spare either way.
fn keep_in_view(top: f32, at: usize, rows: usize, count: usize) -> f32 {
    let (at, spare) = (at as f32, rows as f32 - 2.0);
    let last = count.saturating_sub(rows) as f32;
    top.clamp((at - spare).max(0.0), (at - 1.0).max(0.0)).min(last)
}

/// The categories, and the settings above them.
pub struct Menu {
    pub lists: Vec<Choice>,
    pub at: usize,
    pub top: Slide,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Settings,
    /// A list of channels, and how many there are in it.
    List(List, usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Watch,
    Favourite,
    /// Opens the sound tracks to choose from.
    Sounds,
    Sound(usize),
    Nerds,
    Settings,
}

const ITEMS: [Item; 2] = [Item::Watch, Item::Favourite];

/// What can be done with a channel, and what a programme's about.
pub struct Options {
    pub channel: usize,
    pub programme: Option<Programme>,
    pub items: Vec<Item>,
    pub at: usize,
}

/// What the guide's highlight is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    pub start: i64,
    pub stop: i64,
    /// `None` where nothing's known to be on.
    pub programme: Option<Programme>,
}

pub struct Browse {
    pub view: Option<View>,
    pub list: List,
    /// The list's channels, and which of them is highlighted.
    pub rows: Vec<usize>,
    pub at: usize,
    pub top: Slide,
    /// When the guide's highlight is at. `None` for now, whenever that is.
    when: Option<i64>,
    /// The left edge of the guide, in seconds from `base`, which keeps the numbers small.
    pub left: Slide,
    pub base: i64,
    pub menu: Option<Menu>,
    pub options: Option<Options>,
    /// Since when OK's been held, if that's still to do something.
    pressed: Option<Instant>,
    /// Which key's been held, and since when.
    held: Option<(Key, Instant)>,
    touched: Instant,
}

/// How many rows a held key moves: more and more the longer it's held, as on Android.
fn steps(held: Duration) -> usize {
    match held.as_millis() {
        0..1200 => 1,
        1200..2500 => 2,
        2500..4000 => 4,
        _ => 8,
    }
}

impl Browse {
    pub fn new(now: Instant) -> Browse {
        Browse {
            view: None,
            list: List::All,
            rows: Vec::new(),
            at: 0,
            top: Slide::default(),
            when: None,
            left: Slide::default(),
            base: 0,
            menu: None,
            options: None,
            pressed: None,
            held: None,
            touched: now,
        }
    }

    /// Whether the remote's keys are for this.
    pub fn is_open(&self) -> bool {
        self.view.is_some() || self.options.is_some()
    }

    fn visible(&self) -> usize {
        if self.view == Some(View::Guide) { GUIDE_ROWS } else { LIST_ROWS }
    }

    /// Opens on the channel that's playing, in the list it's being watched from.
    pub fn open(&mut self, view: View, list: List, w: World) {
        self.view = Some(view);
        (self.menu, self.options, self.pressed, self.when) = (None, None, None, None);
        self.touched = w.now;
        self.go_to(w.watching.unwrap_or(0), list, w);
        self.show_now(w);
    }

    pub fn close(&mut self) {
        (self.view, self.menu, self.options, self.pressed, self.held) = (None, None, None, None, None);
    }

    /// Highlights a channel, in this list if it's there, or else in its own category.
    fn go_to(&mut self, channel: usize, list: List, w: World) {
        self.list = list;
        self.rows = w.channels.members(list);
        let mut found = self.rows.iter().position(|row| *row == channel);
        if found.is_none() {
            self.list = w.channels.home(channel);
            self.rows = w.channels.members(self.list);
            found = self.rows.iter().position(|row| *row == channel);
        }
        self.at = found.unwrap_or(0);
        self.centre();
    }

    /// Goes straight to a channel, such as one whose number's been typed.
    pub fn jump(&mut self, channel: usize, w: World) {
        self.touched = w.now;
        (self.menu, self.options) = (None, None);
        self.go_to(channel, self.list, w);
    }

    /// Puts the highlight in the middle of the screen, without gliding there.
    fn centre(&mut self) {
        let rows = self.visible();
        let last = self.rows.len().saturating_sub(rows);
        self.top = Slide::still(self.at.saturating_sub(rows / 2).min(last) as f32);
    }

    fn follow(&mut self) {
        self.top.to = keep_in_view(self.top.to, self.at, self.visible(), self.rows.len());
    }

    /// The highlighted channel, by its place in the lineup.
    pub fn channel(&self) -> Option<usize> {
        self.rows.get(self.at).copied()
    }

    /// The row to show as highlighted. While a held key gets ahead of the list gliding after it, that's
    /// the last one on screen that way.
    pub fn lit(&self) -> usize {
        let first = self.top.at.ceil();
        let last = (self.top.at + self.visible() as f32 - 1.0).floor().max(first);
        self.at.clamp(first as usize, last as usize)
    }

    /// Before the channels change, notes what's highlighted, to find it again in the new ones.
    pub fn before(&self, channels: &Channels) -> (String, Option<Mark>) {
        let mark = self.channel().and_then(|at| channels.get(at)).map(Mark::of);
        (channels.write(self.list), mark)
    }

    pub fn after(&mut self, (list, mark): (String, Option<Mark>), w: World) {
        let was = self.at;
        self.list = w.channels.read(&list);
        self.rows = w.channels.members(self.list);
        let found = mark.and_then(|mark| w.channels.find(&mark));
        let row = found.and_then(|at| self.rows.iter().position(|row| *row == at));
        self.at = row.unwrap_or(was).min(self.rows.len().saturating_sub(1));
        let top = keep_in_view(self.top.to, self.at, self.visible(), self.rows.len());
        // These are about channels by their old places.
        let menu = self.menu.take();
        (self.top, self.options) = (Slide::still(top), None);
        if self.rows.is_empty() {
            self.close();
        } else if let Some(old) = menu {
            self.open_menu(w);
            if let (Some(new), Some(Choice::Settings)) = (&mut self.menu, old.lists.get(old.at)) {
                (new.at, new.top) = (0, Slide::default());
            }
        }
    }

    // The guide's times.

    /// Where the highlight is, in time.
    pub fn when(&self, w: World) -> i64 {
        self.when.unwrap_or(w.time)
    }

    /// What's on a channel at a time, or the gap there is in what's known of it.
    pub fn spot(guide: &Guide, channel: &Channel, time: i64) -> Spot {
        let none: &[Programme] = &[];
        let all = guide.of(channel).map_or(none, |all| all);
        let next = all.partition_point(|p| p.start <= time);
        let before = next.checked_sub(1).map(|i| &all[i]);
        match before {
            Some(p) if p.stop > time => Spot { start: p.start, stop: p.stop, programme: Some(p.clone()) },
            _ => Spot {
                start: before.map_or(i64::MIN, |p| p.stop),
                stop: all.get(next).map_or(i64::MAX, |p| p.start),
                programme: None,
            },
        }
    }

    pub fn highlighted(&self, w: World) -> Option<Spot> {
        Some(Self::spot(w.guide, w.channels.get(self.channel()?)?, self.when(w)))
    }

    /// Shows the guide from now.
    fn show_now(&mut self, w: World) {
        self.when = None;
        self.base = half_hour(w.time);
        self.left = Slide::still(0.0);
    }

    fn move_to(&mut self, time: i64, w: World) {
        self.when = (time > w.time).then_some(time);
        // The start of what's highlighted is on screen, with some of the rest of it.
        let start = self.when(w) - self.base;
        let left = self.left.to as i64;
        let edge = if start < left {
            half_hour(start)
        } else if start > left + WINDOW - 40 * MINUTE {
            half_hour(start) - SLOT
        } else {
            left
        };
        self.left.to = edge.max(0) as f32;
    }

    fn later(&mut self, w: World) {
        let Some(spot) = self.highlighted(w) else { return };
        let next = if spot.stop == i64::MAX { half_hour(self.when(w)) + SLOT } else { spot.stop };
        if next < half_hour(w.time) + w.days * 24 * HOUR {
            self.move_to(next, w);
        }
    }

    /// Goes to the programme before. False if that's over already, as it can't be watched.
    fn earlier(&mut self, w: World) -> bool {
        let Some(channel) = self.channel().and_then(|at| w.channels.get(at)) else { return false };
        let Some(when) = self.when else { return false };
        let spot = Self::spot(w.guide, channel, when);
        if spot.programme.is_some() && spot.start <= w.time {
            return false;
        }
        let endless = |spot: &Spot| spot.start == i64::MIN || spot.stop == i64::MAX;
        // Through a gap with no end, half an hour at a time.
        let slot = if endless(&spot) { half_hour(when - 1) } else { i64::MIN };
        let edge = slot.max(spot.start.saturating_sub(1)).max(w.time);
        let before = Self::spot(w.guide, channel, edge);
        let to = if endless(&before) { half_hour(edge).max(before.start) } else { before.start };
        self.move_to(to, w);
        true
    }

    // The remote.

    fn move_by(&mut self, rows: usize, down: bool, stop: bool) {
        let count = self.rows.len();
        self.at = moved(self.at, rows, down, stop, count);
        self.follow();
    }

    pub fn key(&mut self, key: Key, repeat: bool, w: World) -> Option<Did> {
        self.touched = w.now;
        if !repeat || self.held.is_none_or(|(held, _)| held != key) {
            self.held = Some((key, w.now));
        }
        let held = self.held.map_or(Duration::ZERO, |(_, since)| w.now - since);
        if key == Key::Ok {
            if !repeat {
                self.pressed = Some(w.now);
            }
            return None;
        }
        // Another key means OK isn't being held for anything.
        self.pressed = None;
        let (up_down, rows) = (matches!(key, Key::Up | Key::Down), if repeat { steps(held) } else { 1 });
        if let Some(options) = &mut self.options {
            match key {
                Key::Up | Key::Down => options.at = moved(options.at, 1, key == Key::Down, repeat, options.items.len()),
                Key::Back | Key::Left if !repeat => self.options = None,
                Key::Guide if !repeat => return self.done(),
                _ => {}
            }
            return None;
        }
        if let Some(menu) = &mut self.menu {
            let page = MENU_ROWS - 1;
            let count = menu.lists.len();
            match key {
                _ if up_down => menu.at = moved(menu.at, rows, key == Key::Down, repeat, count),
                Key::ChannelUp => menu.at = moved(menu.at, page, false, true, count),
                Key::ChannelDown => menu.at = moved(menu.at, page, true, true, count),
                Key::Right if !repeat => self.menu = None,
                Key::Left if !repeat => return Some(Did::Settings),
                Key::Back if !repeat && self.view == Some(View::Guide) => return Some(Did::Back),
                Key::Back if !repeat => self.menu = None,
                Key::Guide if !repeat => return self.done(),
                _ => {}
            }
            if let Some(menu) = &mut self.menu {
                menu.top.to = keep_in_view(menu.top.to, menu.at, MENU_ROWS, count);
            }
            return None;
        }
        let guide = self.view == Some(View::Guide);
        let page = self.visible() - 1;
        match key {
            _ if up_down => self.move_by(rows, key == Key::Down, repeat),
            Key::ChannelUp => self.move_by(page, false, true),
            Key::ChannelDown => self.move_by(page, true, true),
            Key::Right if guide => self.later(w),
            // The same channels, as a guide.
            Key::Right | Key::Guide if !guide && !repeat => {
                self.view = Some(View::Guide);
                self.centre();
                self.show_now(w);
            }
            Key::Left if guide && self.earlier(w) => {}
            // Held to come back to now, it stops there.
            Key::Left if !repeat => self.open_menu(w),
            Key::Back if guide && !repeat => self.open_menu(w),
            Key::Back | Key::Guide if !repeat => return self.done(),
            _ => {}
        }
        None
    }

    fn done(&mut self) -> Option<Did> {
        self.close();
        Some(Did::Closed)
    }

    fn open_menu(&mut self, w: World) {
        let lists = w.channels.lists().into_iter().map(|(list, count)| Choice::List(list, count));
        let lists: Vec<Choice> = std::iter::once(Choice::Settings).chain(lists).collect();
        let here = |choice: &Choice| matches!(choice, Choice::List(list, _) if *list == self.list);
        let at = lists.iter().position(here).unwrap_or(1);
        let top = at.saturating_sub(MENU_ROWS / 2).min(lists.len().saturating_sub(MENU_ROWS));
        self.menu = Some(Menu { lists, at, top: Slide::still(top as f32) });
    }

    /// OK's been let go. That's when a press counts, unless it was held.
    pub fn release(&mut self, key: Key, w: World) -> Option<Did> {
        if self.held.is_some_and(|(held, _)| held == key) {
            self.held = None;
        }
        if key != Key::Ok {
            return None;
        }
        self.pressed.take()?;
        self.choose(w)
    }

    fn choose(&mut self, w: World) -> Option<Did> {
        if let Some(options) = self.options.take() {
            return match options.items[options.at] {
                Item::Watch => {
                    let list = if self.view.is_some() { self.list } else { w.channels.home(options.channel) };
                    self.close();
                    Some(Did::Watch(options.channel, list))
                }
                Item::Favourite => Some(Did::Favourite(options.channel, !w.channels.is_favourite(options.channel))),
                Item::Sounds => {
                    let (items, at) = ((0..w.sounds.len()).map(Item::Sound).collect(), w.sound.unwrap_or(0));
                    self.options = Some(Options { items, at, programme: None, ..options });
                    None
                }
                Item::Sound(which) => Some(Did::Sound(which)),
                Item::Nerds => Some(Did::Nerds),
                Item::Settings => Some(Did::Settings),
            };
        }
        if let Some(menu) = &self.menu {
            let Choice::List(list, count) = *menu.lists.get(menu.at)? else { return Some(Did::Settings) };
            if count > 0 {
                self.menu = None;
                self.list = list;
                self.rows = w.channels.members(list);
                self.at = self.rows.iter().position(|row| Some(*row) == w.watching).unwrap_or(0);
                self.centre();
            }
            return None;
        }
        let channel = self.channel()?;
        // What isn't on yet can't be watched, so this says what it is.
        let later = self.when.is_some_and(|when| when > w.time) && self.view == Some(View::Guide);
        if later && let Some(spot) = self.highlighted(w).filter(|spot| spot.start > w.time && spot.programme.is_some())
        {
            self.options = Some(Options { channel, programme: spot.programme, items: ITEMS.into(), at: 0 });
            return None;
        }
        let list = self.list;
        self.close();
        Some(Did::Watch(channel, list))
    }

    /// Opens a channel's options, wherever that's from.
    fn show_options(&mut self, channel: usize, w: World) {
        let when = if self.view == Some(View::Guide) { self.when(w) } else { w.time };
        let programme = w.channels.get(channel).and_then(|c| Self::spot(w.guide, c, when).programme);
        (self.touched, self.pressed) = (w.now, None);
        let items = if self.view.is_some() {
            ITEMS.into()
        } else {
            let sounds = (w.sounds.len() > 1).then_some(Item::Sounds);
            [Item::Favourite].into_iter().chain(sounds).chain([Item::Nerds, Item::Settings]).collect()
        };
        self.options = Some(Options { channel, programme, items, at: 0 });
    }

    /// Something over it was in use until now, so it stays a while longer.
    pub fn touch(&mut self, now: Instant) {
        self.touched = now;
    }

    /// OK's been pressed while watching, which might become a long press.
    pub fn press(&mut self, now: Instant) {
        self.pressed = Some(now);
    }

    /// Whether OK was still to do something, now that it's been let go while watching.
    pub fn let_go(&mut self) -> bool {
        self.pressed.take().is_some()
    }

    /// The pointer's wheel goes up and down, and stops at the ends.
    pub fn wheel(&mut self, down: bool, w: World) {
        self.held = None;
        self.key(if down { Key::Down } else { Key::Up }, true, w);
        self.held = None;
    }

    /// Does what's due by now.
    pub fn tick(&mut self, w: World) -> Option<Did> {
        if self.pressed.is_some_and(|since| w.now - since >= HOLD) {
            self.pressed = None;
            if self.options.is_none() && self.menu.is_none() {
                let channel = if self.view.is_some() { self.channel() } else { w.watching };
                if let Some(channel) = channel {
                    self.show_options(channel, w);
                }
            }
        }
        if !self.is_open() {
            return None;
        }
        if w.now >= self.closes() {
            return self.done();
        }
        if self.view == Some(View::Guide) {
            // Time passes, and the guide with it.
            if self.when.is_some_and(|when| when <= w.time) {
                self.when = None;
            }
            let hour = half_hour(w.time);
            if hour != self.base {
                let by = (hour - self.base) as f32;
                self.base = hour;
                self.left = Slide { at: (self.left.at - by).max(0.0), to: (self.left.to - by).max(0.0) };
            }
        }
        None
    }

    fn closes(&self) -> Instant {
        self.touched + if self.view == Some(View::Guide) { GUIDE_CLOSES } else { LIST_CLOSES }
    }

    /// When something next changes by itself.
    pub fn wakes(&self) -> Option<Instant> {
        let hold = self.pressed.map(|since| since + HOLD);
        [hold, self.is_open().then(|| self.closes())].into_iter().flatten().min()
    }

    /// Moves everything that's gliding on by so many seconds.
    pub fn glide(&mut self, seconds: f32) {
        self.top.step(seconds, self.visible() as f32);
        self.left.step(seconds, WINDOW as f32);
        if let Some(menu) = &mut self.menu {
            menu.top.step(seconds, MENU_ROWS as f32);
        }
    }

    pub fn moving(&self) -> bool {
        self.is_open()
            && (self.top.moving() || self.left.moving() || self.menu.as_ref().is_some_and(|menu| menu.top.moving()))
    }

    /// The channels whose programmes it needs, the ones on screen first, and then those it's heading
    /// for.
    pub fn wants(&self) -> Vec<usize> {
        let rows = self.visible();
        let (top, to) = (self.top.at as usize, self.top.to as usize);
        let (from, until) = (to.saturating_sub(rows), (to + 2 * rows).min(self.rows.len()));
        let screen = top..(top + rows + 1).min(self.rows.len());
        let mut wanted: Vec<usize> = self.rows[screen.clone().start.min(screen.end)..screen.end].to_vec();
        let next = if to >= top { (from..until).collect::<Vec<_>>() } else { (from..until).rev().collect() };
        wanted.extend(self.channel());
        wanted.extend(next.into_iter().map(|row| self.rows[row]));
        wanted
    }

    // The pointer.

    /// The pointer's on a row, so many from the top of the list on screen, and in the guide at a time.
    /// False if there's nothing there.
    pub fn point(&mut self, row: f32, when: Option<i64>, w: World) -> bool {
        let row = (self.top.at + row) as usize;
        if row >= self.rows.len() {
            return false;
        }
        (self.touched, self.at) = (w.now, row);
        if let Some(when) = when {
            self.when = (when > w.time).then_some(when);
        }
        true
    }

    pub fn point_menu(&mut self, row: f32, w: World) -> bool {
        let Some(menu) = &mut self.menu else { return false };
        let row = (menu.top.at + row) as usize;
        let on = row < menu.lists.len();
        if on {
            (self.touched, menu.at) = (w.now, row);
        }
        on
    }

    pub fn point_option(&mut self, item: usize, w: World) {
        if let Some(options) = &mut self.options {
            (self.touched, options.at) = (w.now, item);
        }
    }
}

/// Where so many rows up or down is. Past either end it goes round, unless it's to stop there.
pub fn moved(at: usize, rows: usize, down: bool, stop: bool, count: usize) -> usize {
    let Some(last) = count.checked_sub(1) else { return 0 };
    match (down, stop) {
        (true, _) if at + rows <= last => at + rows,
        (true, true) => last,
        (true, false) => 0,
        (false, _) if at >= rows => at - rows,
        (false, true) => 0,
        (false, false) => last,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::tests::{channel, lineup};
    use crate::guide::tests::{guide, programme};
    use store::Lineup;

    /// A half-hour, for programmes to be easy to follow.
    const T: i64 = 1_000_000 * SLOT;

    struct Try {
        browse: Browse,
        channels: Channels,
        guide: Guide,
        start: Instant,
        time: i64,
        watching: Option<usize>,
        sounds: Vec<String>,
    }

    impl Try {
        fn new(view: View, channels: Channels) -> Try {
            let start = Instant::now();
            let on = |i: usize, all: &[(i64, i64, &str)]| {
                let all = all.iter().map(|(from, to, title)| programme(T + from * MINUTE, T + to * MINUTE, title));
                (channels.get(i).unwrap(), all.collect())
            };
            let guide = guide(vec![
                on(0, &[(-30, 30, "A1"), (30, 90, "A2"), (90, 400, "A3"), (400, 430, "A4")]),
                on(1, &[(0, 60, "B1"), (100, 160, "B2")]),
                on(2, &[]),
            ]);
            let (browse, watching, sounds) = (Browse::new(start), Some(0), Vec::new());
            let mut new = Try { browse, channels, guide, start, time: T + 600, watching, sounds };
            new.with(0, |browse, w| browse.open(view, List::All, w));
            new
        }

        fn with<R>(&mut self, ms: u64, f: impl FnOnce(&mut Browse, World) -> R) -> R {
            let Try { browse, channels, guide, start, time, watching, sounds } = self;
            let (now, sound) = (*start + Duration::from_millis(ms), sounds.len().checked_sub(1));
            let (time, watching) = (*time, *watching);
            f(browse, World { channels, guide, time, now, watching, sounds, sound, nerds: false, days: 3 })
        }

        fn down(&mut self, ms: u64, key: Key) -> Option<Did> {
            self.with(ms, |browse, w| browse.key(key, false, w))
        }

        /// Presses a key and lets it go.
        fn press(&mut self, ms: u64, key: Key) -> Option<Did> {
            let did = self.down(ms, key);
            did.or(self.with(ms + 100, |browse, w| browse.release(key, w)))
        }

        fn title(&mut self) -> String {
            let spot = self.with(0, |browse, w| browse.highlighted(w)).unwrap();
            spot.programme.map(|p| p.title).unwrap_or_default()
        }

        fn name(&self) -> &str {
            &self.channels.get(self.browse.channel().unwrap()).unwrap().name
        }
    }

    fn six(view: View) -> Try {
        Try::new(view, Channels::new(lineup(), Vec::new()))
    }

    fn many(view: View) -> Try {
        let channels = (0..1000).map(|i| channel(1, &format!("c{i}"), None, 0)).collect();
        let mut lineup = Lineup { channels, ..lineup() };
        lineup.playlists.pop();
        Try::new(view, Channels::new(lineup, Vec::new()))
    }

    #[test]
    fn the_list_opens_on_whats_playing_and_ok_watches() {
        let mut t = six(View::List);
        assert_eq!(t.name(), "a");
        t.press(100, Key::Down);
        assert_eq!(t.down(300, Key::Ok), None);
        assert_eq!(t.with(400, |b, w| b.release(Key::Ok, w)), Some(Did::Watch(1, List::All)));
        assert!(!t.browse.is_open());
        // The end of the press that chose it does nothing more.
        assert_eq!(t.with(450, |b, w| b.release(Key::Ok, w)), None);
    }

    #[test]
    fn holding_ok_opens_the_options_while_its_still_held() {
        let mut t = six(View::List);
        t.down(1000, Key::Ok);
        assert_eq!(t.browse.wakes(), Some(t.start + Duration::from_millis(1500)));
        t.with(1400, |b, w| b.tick(w));
        assert!(t.browse.options.is_none());
        t.with(1500, |b, w| b.tick(w));
        assert_eq!(t.browse.options.as_ref().unwrap().programme.as_ref().unwrap().title, "A1");
        // Letting go doesn't choose anything in them.
        t.with(1600, |b, w| b.key(Key::Ok, true, w));
        assert_eq!(t.with(1700, |b, w| b.release(Key::Ok, w)), None);
        assert!(t.browse.options.is_some());
        t.press(2000, Key::Down);
        assert_eq!(t.press(2200, Key::Ok), Some(Did::Favourite(0, true)));
        assert!(t.browse.options.is_none() && t.browse.view == Some(View::List));
    }

    #[test]
    fn options_can_be_opened_while_watching() {
        let mut t = six(View::List);
        t.browse.close();
        let now = t.start + Duration::from_millis(100);
        t.browse.press(now);
        t.with(700, |b, w| b.tick(w));
        assert!(t.browse.is_open() && t.browse.view.is_none());
        assert_eq!(t.browse.options.as_ref().unwrap().items, [Item::Favourite, Item::Nerds, Item::Settings]);
        assert_eq!(t.press(1000, Key::Back), None);
        assert!(!t.browse.is_open());
    }

    #[test]
    fn a_sound_track_can_be_chosen_while_watching() {
        let mut t = six(View::List);
        t.browse.close();
        t.sounds = vec!["English".into(), "German".into()];
        t.browse.press(t.start);
        t.with(700, |b, w| b.tick(w));
        assert_eq!(t.browse.options.as_ref().unwrap().items[1], Item::Sounds);
        t.press(1000, Key::Down);
        assert_eq!(t.press(1200, Key::Ok), None);
        // On the one that's playing.
        let options = t.browse.options.as_ref().unwrap();
        assert_eq!((options.items.as_slice(), options.at), (&[Item::Sound(0), Item::Sound(1)][..], 1));
        t.press(1400, Key::Up);
        assert_eq!(t.press(1600, Key::Ok), Some(Did::Sound(0)));
        assert!(!t.browse.is_open());
    }

    #[test]
    fn the_categories_stay_open_when_the_channels_change() {
        let mut t = six(View::Guide);
        t.press(100, Key::Back);
        for (at, category) in [(0, "a"), (3, "b")] {
            t.with(200, |b, _| b.menu.as_mut().unwrap().at = at);
            let kept = t.browse.before(&t.channels);
            let mut new = lineup();
            new.categories[0].name = category.into();
            t.channels.set_lineup(new);
            t.with(300, |b, w| b.after(kept, w));
            // On the settings if it was, or else on the list that's in use.
            let menu = t.browse.menu.as_ref().unwrap();
            let on_settings = menu.lists[menu.at] == Choice::Settings;
            assert!(on_settings == (at == 0) && (on_settings || menu.lists[menu.at] == Choice::List(List::All, 6)));
        }
    }

    #[test]
    fn the_settings_are_above_the_categories() {
        let mut t = six(View::Guide);
        t.press(100, Key::Back);
        assert_eq!(t.press(300, Key::Left), Some(Did::Settings));
        t.with(500, |b, _| b.menu.as_mut().unwrap().at = 1);
        t.press(500, Key::Up);
        assert_eq!(t.press(700, Key::Ok), Some(Did::Settings));
        // They're still there to come back to.
        assert!(t.browse.menu.is_some());
    }

    #[test]
    fn a_held_key_speeds_up_and_stops_at_the_end() {
        let mut t = many(View::List);
        t.down(0, Key::Down);
        let mut last = 0;
        for ms in (500..8000).step_by(50) {
            t.with(ms, |b, w| b.key(Key::Down, true, w));
            let step = t.browse.at - last;
            last = t.browse.at;
            assert!(
                ms == 500
                    || step
                        == if ms < 1200 {
                            1
                        } else if ms < 2500 {
                            2
                        } else if ms < 4000 {
                            4
                        } else {
                            8
                        }
            );
        }
        for ms in (8000..20_000).step_by(50) {
            t.with(ms, |b, w| b.key(Key::Down, true, w));
        }
        assert_eq!((t.browse.at, t.browse.top.to), (999, (1000 - LIST_ROWS) as f32));
        // A new press goes on from there, round to the start.
        t.press(21_000, Key::Down);
        assert_eq!((t.browse.at, t.browse.top.to), (0, 0.0));
        t.press(21_500, Key::ChannelDown);
        assert_eq!(t.browse.at, LIST_ROWS - 1);
        t.press(22_000, Key::ChannelUp);
        t.press(22_500, Key::Up);
        assert_eq!(t.browse.at, 999);
    }

    #[test]
    fn the_highlight_stays_on_screen_and_glides_there_quickly() {
        let mut t = many(View::Guide);
        for i in 0..300 {
            t.press(i * 200, if i % 7 < 5 { Key::Down } else { Key::ChannelDown });
            let (at, top) = (t.browse.at as f32, t.browse.top.to);
            assert!(at >= top && at < top + GUIDE_ROWS as f32, "{at} {top}");
            t.browse.glide(0.016);
            assert!((t.browse.top.at - top).abs() <= GUIDE_ROWS as f32);
            let lit = t.browse.lit() as f32 - t.browse.top.at;
            assert!((0.0..=GUIDE_ROWS as f32 - 1.0).contains(&lit), "{lit}");
        }
        assert!(t.browse.moving());
        for _ in 0..60 {
            t.browse.glide(0.016);
        }
        assert!(!t.browse.moving());
        assert_eq!(t.browse.lit(), t.browse.at);
    }

    #[test]
    fn right_and_left_go_through_programmes_from_now_on() {
        let mut t = six(View::Guide);
        assert_eq!(t.title(), "A1");
        for title in ["A2", "A3", "A4"] {
            t.press(100, Key::Right);
            assert_eq!(t.title(), title);
        }
        // Far enough along to see it.
        assert!(t.browse.left.to as i64 >= 400 * MINUTE - WINDOW && t.browse.left.to as i64 <= 400 * MINUTE);
        // Then there's nothing known, so half an hour at a time.
        t.press(200, Key::Right);
        assert_eq!((t.title().as_str(), t.browse.when), ("", Some(T + 430 * MINUTE)));
        t.press(200, Key::Right);
        assert_eq!(t.browse.when, Some(T + 450 * MINUTE));
        for title in ["A4", "A3", "A2", "A1"] {
            t.press(300, Key::Left);
            assert_eq!(t.title(), title);
        }
        assert_eq!((t.browse.when, t.browse.left.to), (None, 0.0));
        // Held, it stops at now. A new press opens the categories.
        t.with(400, |b, w| b.key(Key::Left, true, w));
        assert!(t.browse.menu.is_none());
        t.press(500, Key::Left);
        assert!(t.browse.menu.is_some());
    }

    #[test]
    fn up_and_down_stay_at_the_same_time() {
        let mut t = six(View::Guide);
        t.press(100, Key::Right);
        t.press(200, Key::Right);
        t.press(300, Key::Down);
        // Ninety minutes on there's a gap, up to B2.
        assert_eq!((t.name().to_owned(), t.title().as_str()), ("b".into(), ""));
        t.press(400, Key::Right);
        assert_eq!(t.title(), "B2");
        t.press(500, Key::Down);
        t.press(600, Key::Up);
        assert_eq!(t.title(), "B2");
        t.press(700, Key::Left);
        t.press(800, Key::Left);
        assert_eq!(t.title(), "B1");
        // Nothing's known about the third at all.
        t.press(900, Key::Down);
        assert_eq!(t.title(), "");
        t.press(1000, Key::Right);
        assert_eq!(t.browse.when, Some(T + SLOT));
        t.press(1100, Key::Left);
        assert_eq!(t.browse.when, None);
    }

    #[test]
    fn ok_in_the_guide_watches_whats_on_and_describes_whats_later() {
        let mut t = six(View::Guide);
        t.press(100, Key::Right);
        assert_eq!(t.press(200, Key::Ok), None);
        assert_eq!(t.browse.options.as_ref().unwrap().programme.as_ref().unwrap().title, "A2");
        assert_eq!(t.press(400, Key::Ok), Some(Did::Watch(0, List::All)));

        let mut t = six(View::Guide);
        assert_eq!(t.press(100, Key::Ok), Some(Did::Watch(0, List::All)));
        // Where nothing's known, it's the channel that's meant.
        let mut t = six(View::Guide);
        t.press(100, Key::Down);
        t.press(200, Key::Down);
        t.press(300, Key::Right);
        assert_eq!(t.press(400, Key::Ok), Some(Did::Watch(2, List::All)));
    }

    #[test]
    fn categories_open_from_the_side_and_back_goes_on_from_them() {
        let mut t = six(View::Guide);
        t.watching = Some(3);
        assert_eq!(t.press(100, Key::Back), None);
        let menu = t.browse.menu.as_ref().unwrap();
        assert!(matches!(menu.lists[menu.at], Choice::List(List::All, 6)) && menu.lists.len() == 8);
        // Right closes them again, changing nothing.
        t.press(200, Key::Right);
        assert!(t.browse.menu.is_none() && t.browse.list == List::All);
        t.press(300, Key::Left);
        assert_eq!(t.press(400, Key::Back), Some(Did::Back));
        for ms in [500, 600, 700, 800] {
            t.press(ms, Key::Down);
        }
        t.press(900, Key::Ok);
        assert_eq!((t.browse.list, t.name()), (List::Category(2), "d"));
        // There aren't any favourites, so that can't be chosen.
        t.press(1000, Key::Left);
        t.with(1100, |b, _| b.menu.as_mut().unwrap().at = 1);
        t.press(1200, Key::Ok);
        assert!(t.browse.menu.is_some() && t.browse.list == List::Category(2));

        let mut t = six(View::List);
        t.press(100, Key::Left);
        assert!(t.browse.menu.is_some());
        t.press(200, Key::Back);
        assert!(t.browse.menu.is_none());
        assert_eq!(t.press(300, Key::Back), Some(Did::Closed));
    }

    #[test]
    fn the_guide_key_goes_from_list_to_guide_to_picture() {
        let mut t = six(View::List);
        t.press(100, Key::Down);
        t.press(200, Key::Guide);
        assert_eq!((t.browse.view, t.name()), (Some(View::Guide), "b"));
        assert_eq!(t.press(300, Key::Guide), Some(Did::Closed));
    }

    #[test]
    fn a_typed_number_goes_there_in_whatever_list_has_it() {
        let mut t = six(View::Guide);
        t.with(0, |b, w| b.open(View::Guide, List::Category(0), w));
        t.with(100, |b, w| b.jump(1, w));
        assert_eq!((t.name(), t.browse.list), ("b", List::Category(0)));
        t.with(200, |b, w| b.jump(3, w));
        assert_eq!((t.name(), t.browse.list), ("d", List::Category(2)));
    }

    #[test]
    fn they_close_when_theyre_left_alone() {
        let mut t = six(View::List);
        assert_eq!(t.with(29_000, |b, w| b.tick(w)), None);
        assert_eq!(t.with(30_000, |b, w| b.tick(w)), Some(Did::Closed));
        let mut t = six(View::Guide);
        t.press(60_000, Key::Down);
        assert_eq!(t.with(300_000, |b, w| b.tick(w)), None);
        assert_eq!(t.with(361_000, |b, w| b.tick(w)), Some(Did::Closed));
        assert_eq!(t.browse.wakes(), None);
    }

    #[test]
    fn the_guide_moves_on_as_time_passes() {
        let mut t = six(View::Guide);
        t.press(100, Key::Right);
        assert_eq!((t.title().as_str(), t.browse.base), ("A2", T));
        t.time = T + 31 * MINUTE;
        t.with(200, |b, w| b.tick(w));
        assert_eq!((t.title().as_str(), t.browse.when, t.browse.base), ("A2", None, T + SLOT));
        assert_eq!(t.browse.left.to, 0.0);
    }

    #[test]
    fn a_refreshed_playlist_keeps_the_highlight() {
        let mut t = six(View::Guide);
        t.press(100, Key::Down);
        t.press(200, Key::Down);
        let kept = t.browse.before(&t.channels);
        let mut new = lineup();
        new.channels.remove(0);
        t.channels.set_lineup(new);
        t.with(300, |b, w| b.after(kept, w));
        assert_eq!((t.name(), t.browse.at), ("c", 1));
        let kept = t.browse.before(&t.channels);
        t.channels.set_lineup(Lineup::default());
        t.with(400, |b, w| b.after(kept, w));
        assert!(!t.browse.is_open());
    }

    #[test]
    fn programmes_are_wanted_for_whats_on_screen_first() {
        let mut t = many(View::Guide);
        for ms in 0..20 {
            t.press(ms * 200, Key::Down);
        }
        t.browse.top.at = t.browse.top.to;
        let wants = t.browse.wants();
        let top = t.browse.top.to as usize;
        assert_eq!(wants[..GUIDE_ROWS], (top..top + GUIDE_ROWS).collect::<Vec<_>>());
        assert!(wants.contains(&(top + 2 * GUIDE_ROWS - 1)) && wants.contains(&(top - GUIDE_ROWS)));
        t.browse.rows.clear();
        assert!(t.browse.wants().is_empty());
    }
}
