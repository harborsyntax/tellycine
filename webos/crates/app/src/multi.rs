//! Multi-view: two channels at once, each with its own sound. Where they go, what the remote does with
//! them, and which can be heard. How it looks is in `multi_view`. Like `zap`, it knows nothing of the TV,
//! which has two outputs for video, so there's no room for more.

use crate::browse::moved;
use crate::decoder::Output;
use platform::keys::Key;
use std::time::{Duration, Instant};
use store::Channel;

pub const MOST: usize = 2;
/// The screen, and the space around each channel on it.
pub const SCREEN: [f32; 4] = [0.0, 0.0, 1920.0, 1080.0];
pub const GAP: f32 = 16.0;

/// The small channel takes at most this share of the screen's width, and is never wider than this share
/// of the big one.
const SMALL_SHARE: f32 = 0.28;
const BIG_RATIO: f32 = 0.45;
const WIDE: f32 = 16.0 / 9.0;

/// How loud a channel can be, and how much that changes at a time.
pub const LOUD: u8 = 100;
const QUIET: u8 = 10;

/// How long the names stay after a key, as they'd mark an OLED screen in the end.
const NAMES: Duration = Duration::from_secs(6);
const FADE: Duration = Duration::from_millis(200);
/// How long without a key before a channel's options close.
const CLOSES: Duration = Duration::from_secs(30);

/// How the channels are arranged. The first is the big one, unless they're all the same size.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Grid,
    /// The rest are in a column beside the big one.
    Side,
    /// They're in a row below it.
    Bottom,
}

const LAYOUTS: [Layout; 3] = [Layout::Grid, Layout::Side, Layout::Bottom];

impl Layout {
    pub fn name(self) -> &'static str {
        match self {
            Layout::Grid => "Side by side",
            Layout::Side => "Side column",
            Layout::Bottom => "Bottom row",
        }
    }

    pub fn read(text: &str) -> Layout {
        LAYOUTS.into_iter().find(|layout| layout.write() == text).unwrap_or_default()
    }

    pub fn write(self) -> &'static str {
        match self {
            Layout::Grid => "grid",
            Layout::Side => "side",
            Layout::Bottom => "bottom",
        }
    }

    fn next(self, forwards: bool) -> Layout {
        let at = LAYOUTS.iter().position(|layout| *layout == self).unwrap_or(0);
        LAYOUTS[moved(at, 1, forwards, false, LAYOUTS.len())]
    }

    /// Where so many widescreen pictures go in part of the screen, as in the Android app.
    pub fn cells(self, count: usize, [x, y, width, height]: [f32; 4], gap: f32) -> Vec<[f32; 4]> {
        let cells = match (self, count) {
            (_, 0) => Vec::new(),
            (_, 1) => {
                let w = (width - gap * 2.0).min((height - gap * 2.0) * WIDE);
                vec![[(width - w) / 2.0, (height - w / WIDE) / 2.0, w, w / WIDE]]
            }
            (Layout::Grid, _) => grid(count, width, height, gap),
            (Layout::Side, _) => side(count - 1, width, height, gap),
            (Layout::Bottom, _) => bottom(count - 1, width, height, gap),
        };
        cells.into_iter().map(|[left, top, w, h]| [x + left, y + top, w, h]).collect()
    }
}

/// Two side by side, or in rows of two.
fn grid(count: usize, width: f32, height: f32, gap: f32) -> Vec<[f32; 4]> {
    let rows = count.div_ceil(2) as f32;
    let w = ((width - gap * 3.0) / 2.0).min((height - gap * (rows + 1.0)) / rows * WIDE);
    let h = w / WIDE;
    let (left, top) = ((width - w * 2.0 - gap) / 2.0, (height - h * rows - gap * (rows - 1.0)) / 2.0);
    (0..count).map(|i| [left + (i % 2) as f32 * (w + gap), top + (i / 2) as f32 * (h + gap), w, h]).collect()
}

/// The big one on the left, with this many small ones in a column on the right.
fn side(small: usize, width: f32, height: f32, gap: f32) -> Vec<[f32; 4]> {
    let many = small as f32;
    let column = (width * SMALL_SHARE).min((height - gap * (many + 1.0)) / many * WIDE);
    let big = (width - column - gap * 3.0).min((height - gap * 2.0) * WIDE);
    let w = column.min(big * BIG_RATIO);
    let h = w / WIDE;
    let (left, top) = ((width - big - gap - w) / 2.0, (height - h * many - gap * (many - 1.0)) / 2.0);
    let first = [left, (height - big / WIDE) / 2.0, big, big / WIDE];
    std::iter::once(first).chain((0..small).map(|i| [left + big + gap, top + i as f32 * (h + gap), w, h])).collect()
}

/// The big one on top, with this many small ones in a row below it.
fn bottom(small: usize, width: f32, height: f32, gap: f32) -> Vec<[f32; 4]> {
    let many = small as f32;
    // The row takes at most a third of the height, so the big one stays that way.
    let w = (width * SMALL_SHARE).min((width - gap * (many + 1.0)) / many).min((height - gap * 3.0) * 0.3 * WIDE);
    let h = w / WIDE;
    let tall = (height - h - gap * 3.0).min((width - gap * 2.0) / WIDE);
    let top = (height - tall - gap - h) / 2.0;
    let left = (width - w * many - gap * (many - 1.0)) / 2.0;
    let first = [(width - tall * WIDE) / 2.0, top, tall * WIDE, tall];
    std::iter::once(first).chain((0..small).map(|i| [left + i as f32 * (w + gap), top + tall + gap, w, h])).collect()
}

/// Why a channel can't join those that are playing, if it can't. `connections` is how many its provider
/// allows at once, if it says.
pub fn refusal(playing: &[&Channel], channel: &Channel, connections: Option<i64>) -> Option<&'static str> {
    if playing.iter().any(|other| (other.playlist, &other.id) == (channel.playlist, &channel.id)) {
        return Some("That channel's already on");
    }
    let used = playing.iter().filter(|other| other.playlist == channel.playlist).count() as i64;
    connections.is_some_and(|most| used >= most).then_some("This playlist only allows one channel at a time")
}

pub struct Tile {
    pub channel: Channel,
    pub output: Output,
    pub sound: bool,
    /// How loud it is when its sound's on.
    pub volume: u8,
}

/// What can be done with a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Sound,
    Volume,
    /// Turns the other channel's sound off.
    Only,
    Again,
    Change,
    Full,
    Enlarge,
    Remove,
    Layout,
}

/// A channel's options.
pub struct Menu {
    pub on: Row,
    /// It's on the left of the screen, away from its channel.
    pub left: bool,
}

/// Something for the rest of the app to do, to a channel by its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Did {
    /// Choose a channel to add.
    Add,
    /// Choose one to show instead.
    Change(usize),
    Again(usize),
    Remove(usize),
    /// Leave multi-view for this one.
    Leave(usize),
    /// Remember the layout.
    Layout,
}

pub struct Multi {
    pub tiles: Vec<Tile>,
    pub layout: Layout,
    /// Which is highlighted. After the last channel is the place to add another.
    pub at: usize,
    pub menu: Option<Menu>,
    opened: Instant,
    touched: Instant,
}

impl Multi {
    pub fn new(first: Channel, layout: Layout, now: Instant) -> Multi {
        let mut multi = Multi { tiles: Vec::new(), layout, at: 0, menu: None, opened: now, touched: now };
        multi.add(first, now);
        multi
    }

    /// Adds a channel, which can be heard if nothing else can, and says which output it's for.
    pub fn add(&mut self, channel: Channel, now: Instant) -> Output {
        let taken = |output| self.tiles.iter().any(|tile| tile.output == output);
        let output = if taken(Output::Main) { Output::Sub } else { Output::Main };
        let sound = !self.tiles.iter().any(|tile| tile.sound);
        self.at = self.tiles.len();
        self.tiles.push(Tile { channel, output, sound, volume: LOUD });
        self.touched = now;
        output
    }

    /// Shows another channel in one's place, with the same sound.
    pub fn change(&mut self, at: usize, channel: Channel, now: Instant) -> Option<Output> {
        let tile = self.tiles.get_mut(at)?;
        tile.channel = channel;
        (self.at, self.touched) = (at, now);
        Some(tile.output)
    }

    /// Takes a channel away, and says which output it was on. Something can still be heard.
    pub fn remove(&mut self, at: usize) -> Option<Output> {
        if at >= self.tiles.len() {
            return None;
        }
        let gone = self.tiles.remove(at);
        if !self.tiles.iter().any(|tile| tile.sound)
            && let Some(first) = self.tiles.first_mut()
        {
            first.sound = true;
        }
        self.at = 0;
        Some(gone.output)
    }

    pub fn has_room(&self) -> bool {
        self.tiles.len() < MOST
    }

    /// Where the channels go, and after them the place to add one.
    pub fn cells(&self) -> Vec<[f32; 4]> {
        self.layout.cells(self.tiles.len() + usize::from(self.has_room()), SCREEN, GAP)
    }

    /// The channel to go on with when leaving: the one that's heard.
    pub fn heard(&self) -> usize {
        self.tiles.iter().position(|tile| tile.sound).unwrap_or(0)
    }

    /// How loud each channel is, by its output.
    pub fn volumes(&self) -> impl Iterator<Item = (Output, u8)> {
        self.tiles.iter().map(|tile| (tile.output, if tile.sound { tile.volume } else { 0 }))
    }

    /// The highlighted channel's options. `stopped` is whether it's given up playing.
    pub fn rows(&self, stopped: bool) -> Vec<Row> {
        let others = self.tiles.len() > 1;
        let rows = [
            (Row::Sound, true),
            (Row::Volume, true),
            (Row::Only, others),
            (Row::Again, stopped),
            (Row::Change, true),
            (Row::Full, true),
            (Row::Enlarge, others && self.at > 0 && self.layout != Layout::Grid),
            (Row::Remove, others),
            (Row::Layout, true),
        ];
        rows.into_iter().filter(|(_, there)| *there).map(|(row, _)| row).collect()
    }

    pub fn key(&mut self, key: Key, repeat: bool, stopped: bool, now: Instant) -> Option<Did> {
        self.touched = now;
        if self.menu.is_some() {
            return self.menu_key(key, repeat, stopped);
        }
        let last = self.tiles.len() + usize::from(self.has_room()) - 1;
        let on = self.at < self.tiles.len();
        match key {
            Key::Right | Key::Down => self.at = (self.at + 1).min(last),
            Key::Left | Key::Up => self.at = self.at.saturating_sub(1),
            _ if repeat => {}
            Key::Ok | Key::Guide if !on => return Some(Did::Add),
            Key::Ok => {
                let [x, _, w, _] = self.cells()[self.at];
                self.menu = Some(Menu { on: Row::Sound, left: x + w / 2.0 > SCREEN[2] / 2.0 });
            }
            Key::Guide => return Some(Did::Change(self.at)),
            Key::Back => return Some(Did::Leave(self.heard())),
            _ => {}
        }
        None
    }

    fn menu_key(&mut self, key: Key, repeat: bool, stopped: bool) -> Option<Did> {
        let rows = self.rows(stopped);
        let menu = self.menu.as_mut()?;
        let at = rows.iter().position(|row| *row == menu.on).unwrap_or(0);
        menu.on = rows[at];
        match (key, menu.on) {
            (Key::Up | Key::Down, _) => menu.on = rows[moved(at, 1, key == Key::Down, repeat, rows.len())],
            (Key::Back | Key::Guide, _) if !repeat => self.menu = None,
            (Key::Left | Key::Right, Row::Volume) => self.louder(key == Key::Right),
            (Key::Left | Key::Right, Row::Layout) if !repeat => return self.lay_out(key == Key::Right),
            (Key::Ok, _) if !repeat => return self.choose(),
            _ => {}
        }
        None
    }

    /// Changes the highlighted channel's volume, which turns its sound on.
    fn louder(&mut self, louder: bool) {
        let Some(tile) = self.tiles.get_mut(self.at) else { return };
        tile.sound = true;
        tile.volume = if louder { (tile.volume + QUIET).min(LOUD) } else { (tile.volume - QUIET).max(QUIET) };
    }

    fn lay_out(&mut self, forwards: bool) -> Option<Did> {
        self.layout = self.layout.next(forwards);
        Some(Did::Layout)
    }

    fn choose(&mut self) -> Option<Did> {
        let (at, row) = (self.at, self.menu.as_ref()?.on);
        let tile = self.tiles.get_mut(at)?;
        match row {
            Row::Sound => tile.sound ^= true,
            // Round to the quietest, for a remote that's only pointed.
            Row::Volume if tile.volume == LOUD => (tile.sound, tile.volume) = (true, QUIET),
            Row::Volume => self.louder(true),
            Row::Layout => return self.lay_out(true),
            Row::Only => self.tiles.iter_mut().enumerate().for_each(|(i, tile)| tile.sound = i == at),
            Row::Enlarge => {
                self.tiles.swap(0, at);
                self.at = 0;
            }
            Row::Again | Row::Change | Row::Full | Row::Remove => {}
        }
        if !matches!(row, Row::Sound | Row::Volume) {
            self.menu = None;
        }
        match row {
            Row::Again => Some(Did::Again(at)),
            Row::Change => Some(Did::Change(at)),
            Row::Full => Some(Did::Leave(at)),
            Row::Remove => Some(Did::Remove(at)),
            _ => None,
        }
    }

    /// Something else was in use until now, or the pointer moved.
    pub fn touch(&mut self, now: Instant) {
        self.touched = now;
    }

    /// Does what's due by now.
    pub fn tick(&mut self, now: Instant) {
        if self.menu.is_some() && now >= self.touched + CLOSES {
            (self.menu, self.touched) = (None, now);
        }
    }

    /// How solid the names are, from 0 for hidden to 1.
    pub fn opacity(&self, now: Instant) -> f32 {
        if self.menu.is_some() {
            return 1.0;
        }
        let over = now.saturating_duration_since(self.touched + NAMES);
        1.0 - (over.as_secs_f32() / FADE.as_secs_f32()).min(1.0)
    }

    /// Whether to say what the keys do, which is until the names first go.
    pub fn is_new(&self, now: Instant) -> bool {
        self.menu.is_none() && now < self.opened + NAMES + FADE
    }

    /// When something next changes by itself.
    pub fn wakes(&self, now: Instant) -> Option<Instant> {
        let next = self.touched + if self.menu.is_some() { CLOSES } else { NAMES };
        (next > now).then_some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::tests::channel;

    fn two(layout: Layout) -> (Multi, Instant) {
        let now = Instant::now();
        let mut multi = Multi::new(channel(1, "a", None, 0), layout, now);
        multi.add(channel(2, "b", None, 0), now);
        (multi, now)
    }

    fn press(multi: &mut Multi, keys: &[Key]) -> Option<Did> {
        keys.iter().map(|key| multi.key(*key, false, false, multi.touched)).last().flatten()
    }

    fn volumes(multi: &Multi) -> Vec<(Output, u8)> {
        multi.volumes().collect()
    }

    #[test]
    fn pictures_fit_the_screen_without_touching() {
        for layout in LAYOUTS {
            for area in [SCREEN, [1344.0, 48.0, 480.0, 270.0]] {
                for count in 1..=4 {
                    let cells = layout.cells(count, area, 8.0);
                    assert_eq!(cells.len(), count);
                    for (i, [x, y, w, h]) in cells.iter().enumerate() {
                        assert!((w / h - WIDE).abs() < 0.01);
                        assert!(
                            *x >= area[0] + 7.9 && x + w <= area[0] + area[2] - 7.9,
                            "{layout:?} {count} {cells:?}"
                        );
                        assert!(
                            *y >= area[1] + 7.9 && y + h <= area[1] + area[3] - 7.9,
                            "{layout:?} {count} {cells:?}"
                        );
                        for [ox, oy, ow, oh] in &cells[..i] {
                            let apart = |a: f32, aw: f32, b: f32, bw: f32| a >= b + bw + 7.9 || b >= a + aw + 7.9;
                            assert!(apart(*x, *w, *ox, *ow) || apart(*y, *h, *oy, *oh));
                        }
                    }
                }
            }
        }
        let widths = |layout: Layout| layout.cells(2, SCREEN, GAP).iter().map(|c| c[2].round()).collect::<Vec<_>>();
        assert_eq!(widths(Layout::Grid), [936.0, 936.0]);
        assert_eq!(widths(Layout::Side), [1334.0, 538.0]);
        assert_eq!(widths(Layout::Bottom), [1297.0, 538.0]);
    }

    #[test]
    fn the_first_is_heard_and_the_next_starts_silent() {
        let (mut multi, _) = two(Layout::Grid);
        assert_eq!(volumes(&multi), [(Output::Main, 100), (Output::Sub, 0)]);
        assert!(!multi.has_room());
        // The one that was added is highlighted. Both can be heard at once.
        press(&mut multi, &[Key::Ok, Key::Ok]);
        assert_eq!(volumes(&multi), [(Output::Main, 100), (Output::Sub, 100)]);
        press(&mut multi, &[Key::Down, Key::Left, Key::Left]);
        assert_eq!(volumes(&multi), [(Output::Main, 100), (Output::Sub, 80)]);
        // Only this one.
        press(&mut multi, &[Key::Down, Key::Ok]);
        assert!(multi.menu.is_none());
        assert_eq!(volumes(&multi), [(Output::Main, 0), (Output::Sub, 80)]);
        assert_eq!(press(&mut multi, &[Key::Back]), Some(Did::Leave(1)));
    }

    #[test]
    fn the_volume_stays_between_quiet_and_loud() {
        let (mut multi, now) = two(Layout::Grid);
        press(&mut multi, &[Key::Ok, Key::Down]);
        for _ in 0..20 {
            multi.key(Key::Left, true, false, now);
        }
        assert_eq!(volumes(&multi)[1], (Output::Sub, 10));
        for _ in 0..20 {
            multi.key(Key::Right, true, false, now);
        }
        assert_eq!(volumes(&multi)[1], (Output::Sub, 100));
        press(&mut multi, &[Key::Ok]);
        assert_eq!(volumes(&multi)[1], (Output::Sub, 10));
    }

    #[test]
    fn a_small_one_can_be_made_the_big_one() {
        let (mut multi, _) = two(Layout::Side);
        press(&mut multi, &[Key::Ok]);
        // Its options are away from it.
        assert!(multi.menu.as_ref().unwrap().left);
        multi.menu.as_mut().unwrap().on = Row::Enlarge;
        press(&mut multi, &[Key::Ok]);
        assert_eq!((multi.tiles[0].channel.name.as_str(), multi.at), ("b", 0));
        // Each keeps its output, so neither has to be opened again.
        assert_eq!(volumes(&multi), [(Output::Sub, 0), (Output::Main, 100)]);
        assert!(!multi.rows(false).contains(&Row::Enlarge));
        assert!(!two(Layout::Grid).0.rows(false).contains(&Row::Enlarge));
    }

    #[test]
    fn removing_the_one_thats_heard_leaves_the_other_heard() {
        let (mut multi, now) = two(Layout::Grid);
        press(&mut multi, &[Key::Left, Key::Ok]);
        multi.menu.as_mut().unwrap().on = Row::Remove;
        assert_eq!(press(&mut multi, &[Key::Ok]), Some(Did::Remove(0)));
        assert_eq!(multi.remove(0), Some(Output::Main));
        assert_eq!(volumes(&multi), [(Output::Sub, 100)]);
        // Then there's a place to add one, which goes on the output that's free.
        assert_eq!(multi.cells().len(), 2);
        assert_eq!(press(&mut multi, &[Key::Right, Key::Right, Key::Ok]), Some(Did::Add));
        assert_eq!(multi.add(channel(1, "c", None, 0), now), Output::Main);
        assert_eq!(volumes(&multi), [(Output::Sub, 100), (Output::Main, 0)]);
        assert_eq!(multi.change(1, channel(1, "d", None, 0), now), Some(Output::Main));
        assert_eq!(volumes(&multi)[1], (Output::Main, 0));
        assert_eq!(multi.remove(5), None);
    }

    #[test]
    fn a_channel_that_stopped_can_be_tried_again() {
        let (mut multi, now) = two(Layout::Grid);
        assert!(!multi.rows(false).contains(&Row::Again));
        multi.key(Key::Ok, false, true, now);
        for _ in 0..3 {
            multi.key(Key::Down, false, true, now);
        }
        assert_eq!(multi.key(Key::Ok, false, true, now), Some(Did::Again(1)));
    }

    #[test]
    fn layouts_go_round_and_are_remembered() {
        let (mut multi, _) = two(Layout::Grid);
        press(&mut multi, &[Key::Ok, Key::Up]);
        for layout in [Layout::Side, Layout::Bottom, Layout::Grid] {
            assert_eq!(press(&mut multi, &[Key::Right]), Some(Did::Layout));
            assert_eq!(multi.layout, layout);
            assert_eq!(Layout::read(layout.write()), layout);
        }
        assert_eq!(press(&mut multi, &[Key::Left]), Some(Did::Layout));
        assert_eq!((multi.layout, Layout::read("")), (Layout::Bottom, Layout::Grid));
    }

    #[test]
    fn a_playlist_has_no_more_channels_open_than_it_allows() {
        let (a, b, other) = (channel(1, "a", None, 0), channel(1, "b", None, 0), channel(2, "a", None, 0));
        assert_eq!(refusal(&[&a], &b, None), None);
        assert_eq!(refusal(&[&a], &b, Some(2)), None);
        assert!(refusal(&[&a], &b, Some(1)).unwrap().contains("only allows one"));
        assert_eq!(refusal(&[&a], &other, Some(1)), None);
        assert_eq!(refusal(&[], &b, Some(1)), None);
        assert!(refusal(&[&a], &a, None).unwrap().contains("already on"));
    }

    #[test]
    fn names_go_after_a_while_and_come_back_with_a_key() {
        let (mut multi, now) = two(Layout::Grid);
        let at = |ms| now + Duration::from_millis(ms);
        assert_eq!((multi.opacity(at(5900)), multi.opacity(at(6500))), (1.0, 0.0));
        assert!(multi.is_new(at(5900)) && !multi.is_new(at(6500)));
        assert_eq!((multi.wakes(now), multi.wakes(at(7000))), (Some(at(6000)), None));
        multi.key(Key::Left, false, false, at(20_000));
        assert_eq!(multi.opacity(at(21_000)), 1.0);
        // Its options stay longer, and then the names once more.
        multi.key(Key::Ok, false, false, at(22_000));
        multi.tick(at(51_000));
        assert!(multi.menu.is_some() && multi.opacity(at(51_000)) == 1.0);
        multi.tick(at(52_000));
        assert!(multi.menu.is_none() && multi.opacity(at(53_000)) == 1.0);
    }
}
