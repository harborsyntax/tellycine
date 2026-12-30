//! How multi-view looks, and what's where on it for the pointer.

use crate::look::{ACCENT, BACK, CLEAR, FAINT, FAINT_ON_LIT, LATER, LIT, ON_LIT, SOLID, TEXT, UNKNOWN};
use crate::multi::{LOUD, Multi, Row};
use platform::keys::Key;
use std::time::Instant;
use ui::{Canvas, Colour, Style};

const BLACK: Colour = [0.0, 0.0, 0.0, 1.0];
/// Around the highlighted channel, in the gap.
const EDGE: f32 = 6.0;
/// A channel narrower than this has a smaller name.
const SMALL: f32 = 700.0;

const PANEL: f32 = 620.0;
const MARGIN: f32 = 52.0;
const TOP: f32 = 136.0;
const PITCH: f32 = 84.0;

const HEAD: Style = Style::bold(38.0);
const PLAIN: Style = Style::regular(30.0);
const NOTE: Style = Style::regular(26.0);

const HOW: &str = "Arrows: move between channels   ·   OK: sound and options   ·   Back: leave multi-view";

#[derive(Clone, Debug, PartialEq)]
struct TileShown {
    area: [f32; 4],
    name: String,
    sound: bool,
    volume: u8,
    trouble: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Panel {
    left: bool,
    title: String,
    /// What each row says, and what it's set to.
    rows: Vec<(&'static str, String)>,
    at: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MultiShown {
    tiles: Vec<TileShown>,
    /// Where another can be added.
    add: Option<[f32; 4]>,
    at: usize,
    /// Of the names, the highlight and the place to add one.
    pub opacity: f32,
    how: bool,
    panel: Option<Panel>,
}

fn row(row: Row, multi: &Multi) -> (&'static str, String) {
    let tile = multi.tiles.get(multi.at);
    let sound = if tile.is_some_and(|tile| tile.sound) { "On" } else { "Off" };
    match row {
        Row::Sound => ("Sound", sound.into()),
        Row::Volume => ("Volume", format!("‹  {}%  ›", tile.map_or(0, |tile| tile.volume))),
        Row::Only => ("Only this channel's sound", String::new()),
        Row::Again => ("Try again", String::new()),
        Row::Change => ("Change channel", String::new()),
        Row::Full => ("Watch full screen", String::new()),
        Row::Enlarge => ("Enlarge", String::new()),
        Row::Remove => ("Remove from multi-view", String::new()),
        Row::Layout => ("Layout", format!("‹  {}  ›", multi.layout.name())),
    }
}

impl MultiShown {
    /// `trouble` is what's wrong with each channel, if anything is, and whether it's given up.
    pub fn of(multi: &Multi, trouble: &[(Option<String>, bool)], now: Instant) -> MultiShown {
        let cells = multi.cells();
        let tiles = multi.tiles.iter().zip(&cells).enumerate().map(|(i, (tile, area))| TileShown {
            area: *area,
            name: tile.channel.name.clone(),
            sound: tile.sound,
            volume: tile.volume,
            trouble: trouble.get(i).and_then(|(why, over)| {
                why.as_ref()
                    .map(|why| if *over { format!("{why} Press OK to try again or change it.") } else { why.clone() })
            }),
        });
        let panel = multi.menu.as_ref().zip(multi.tiles.get(multi.at)).map(|(menu, tile)| {
            let rows = multi.rows(trouble.get(multi.at).is_some_and(|(_, over)| *over));
            Panel {
                left: menu.left,
                title: tile.channel.name.clone(),
                at: rows.iter().position(|row| *row == menu.on).unwrap_or(0),
                rows: rows.into_iter().map(|own| row(own, multi)).collect(),
            }
        });
        MultiShown {
            tiles: tiles.collect(),
            add: cells.get(multi.tiles.len()).copied(),
            at: multi.at,
            opacity: multi.opacity(now),
            how: multi.is_new(now),
            panel,
        }
    }

    pub fn draw(&self, canvas: &mut Canvas) {
        let holes: Vec<[f32; 4]> = self.tiles.iter().map(|tile| tile.area).collect();
        canvas.fill_around(&holes, BLACK);
        for tile in &self.tiles {
            tile.draw_trouble(canvas);
        }
        canvas.opacity = self.opacity;
        for (i, tile) in self.tiles.iter().enumerate() {
            tile.draw(canvas);
            if i == self.at {
                edge(canvas, tile.area);
            }
        }
        if let Some(area) = self.add {
            add(canvas, area, self.at == self.tiles.len());
        }
        if self.how {
            let width = canvas.width(NOTE, HOW) + 72.0;
            canvas.round([(1920.0 - width) / 2.0, 40.0, width, 64.0], 16.0, BACK);
            canvas.text((1920.0 - width) / 2.0 + 36.0, 81.0, NOTE, TEXT, HOW);
        }
        canvas.opacity = 1.0;
        if let Some(panel) = &self.panel {
            panel.draw(canvas);
        }
    }
}

/// A frame just outside an area.
fn edge(canvas: &mut Canvas, [x, y, w, h]: [f32; 4]) {
    let (left, top, wide) = (x - EDGE, y - EDGE, w + EDGE * 2.0);
    canvas.fill([left, top, wide, EDGE], LIT);
    canvas.fill([left, y + h, wide, EDGE], LIT);
    canvas.fill([left, y, EDGE, h], LIT);
    canvas.fill([x + w, y, EDGE, h], LIT);
}

fn add(canvas: &mut Canvas, [x, y, w, h]: [f32; 4], lit: bool) {
    let (back, colour) = if lit { (LIT, ON_LIT) } else { (UNKNOWN, FAINT) };
    canvas.round([x, y, w, h], 14.0, back);
    let (across, down) = (x + w / 2.0, y + h / 2.0);
    canvas.round([across - 28.0, down - 45.0, 56.0, 6.0], 3.0, colour);
    canvas.round([across - 3.0, down - 70.0, 6.0, 56.0], 3.0, colour);
    let text = "Add a channel";
    let width = canvas.width(PLAIN, text);
    canvas.text(across - width / 2.0, down + 40.0, PLAIN, colour, text);
}

impl TileShown {
    fn draw(&self, canvas: &mut Canvas) {
        let [x, y, w, h] = self.area;
        let small = w < SMALL;
        let (size, side, margin) = if small { (24.0, 28.0, 16.0) } else { (30.0, 36.0, 24.0) };
        let tall = side + margin * 2.5;
        canvas.shade([x, y + h - tall, w, tall], CLEAR, BACK);
        let top = y + h - margin - side;
        canvas.speaker(x + margin, top, side, self.sound, if self.sound { ACCENT } else { FAINT });
        let baseline = top + side / 2.0 + size * 0.36;
        let mut room = w - margin * 2.5 - side;
        if self.sound && self.volume < LOUD {
            let style = Style::regular(size);
            room -= canvas.text_before(x + w - margin, baseline, style, TEXT, &format!("{}%", self.volume)) + margin;
        }
        let name = canvas.shorten(Style::bold(size), &self.name, room);
        canvas.text(x + margin * 1.5 + side, baseline, Style::bold(size), TEXT, &name);
    }

    /// What's wrong, in the middle, whether or not its name is showing.
    fn draw_trouble(&self, canvas: &mut Canvas) {
        let Some(trouble) = &self.trouble else { return };
        let [x, y, w, h] = self.area;
        let lines = canvas.wrap(NOTE, trouble, w - 100.0, 5);
        let width = lines.iter().map(|line| canvas.width(NOTE, line)).fold(0.0, f32::max) + 56.0;
        let tall = lines.len() as f32 * 36.0 + 32.0;
        let top = y + (h - tall) / 2.0;
        canvas.round([x + (w - width) / 2.0, top, width, tall], 14.0, BACK);
        for (i, line) in lines.iter().enumerate() {
            let left = x + (w - canvas.width(NOTE, line)) / 2.0;
            canvas.text(left, top + 43.0 + i as f32 * 36.0, NOTE, TEXT, line);
        }
    }
}

impl Panel {
    fn draw(&self, canvas: &mut Canvas) {
        let x = if self.left { 0.0 } else { 1920.0 - PANEL };
        canvas.fill([x, 0.0, PANEL, 1080.0], SOLID);
        let (left, right) = (x + MARGIN, x + PANEL - MARGIN);
        let title = canvas.shorten(HEAD, &self.title, right - left);
        canvas.text(left, 86.0, HEAD, ACCENT, &title);
        for (i, (name, value)) in self.rows.iter().enumerate() {
            let y = TOP + i as f32 * PITCH;
            let lit = i == self.at;
            canvas.round([left - 24.0, y, right - left + 48.0, PITCH - 8.0], 14.0, if lit { LIT } else { LATER });
            canvas.text(left, y + 48.0, PLAIN, if lit { ON_LIT } else { TEXT }, name);
            canvas.text_before(right, y + 48.0, PLAIN, if lit { FAINT_ON_LIT } else { ACCENT }, value);
        }
    }
}

/// Has the highlight follow the pointer, and gives the key that a click there amounts to.
pub fn point(multi: &mut Multi, x: f32, y: f32, stopped: bool, now: Instant) -> Option<Key> {
    multi.touch(now);
    let rows = multi.rows(stopped);
    if let Some(menu) = &mut multi.menu {
        let from = if menu.left { 0.0 } else { 1920.0 - PANEL };
        if !(from..from + PANEL).contains(&x) {
            return Some(Key::Back);
        }
        let row = *rows.get(((y - TOP) / PITCH).floor().max(-1.0) as usize).filter(|_| y >= TOP)?;
        menu.on = row;
        return Some(Key::Ok);
    }
    let within = |[left, top, w, h]: &[f32; 4]| (*left..left + w).contains(&x) && (*top..top + h).contains(&y);
    multi.at = multi.cells().iter().position(within)?;
    Some(Key::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channels::tests::channel;
    use crate::multi::Layout;

    #[test]
    fn the_options_fit_and_the_pointer_finds_them() {
        let now = Instant::now();
        let mut multi = Multi::new(channel(1, "a", None, 0), Layout::Side, now);
        multi.add(channel(1, "b", None, 0), now);
        assert_eq!(point(&mut multi, 5.0, 5.0, true, now), None);
        assert_eq!((point(&mut multi, 1800.0, 540.0, true, now), multi.at), (Some(Key::Ok), 1));
        multi.key(Key::Ok, false, true, now);
        assert!(TOP + multi.rows(true).len() as f32 * PITCH <= 1000.0);
        assert_eq!(point(&mut multi, 300.0, TOP + PITCH * 3.5, true, now), Some(Key::Ok));
        assert_eq!(multi.menu.as_ref().unwrap().on, Row::Again);
        assert_eq!(point(&mut multi, 300.0, 100.0, true, now), None);
        assert_eq!(point(&mut multi, 300.0, 1070.0, true, now), None);
        assert_eq!(point(&mut multi, 1500.0, 500.0, true, now), Some(Key::Back));
    }
}
