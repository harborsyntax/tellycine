//! How the settings look, and what's where on them for the pointer.

use crate::look::{ACCENT, CHIP, FAINT, FAINT_ON_LIT, LATER, LEFT, LIT, ON_LIT, SHADE, SOLID, TEXT};
use crate::settings::{Facts, Page, Row, Settings};
use platform::keys::Key;
use qrcodegen::{QrCode, QrCodeEcc};
use std::rc::Rc;
use std::time::Instant;
use ui::{Canvas, Style};

const WIDTH: f32 = 1000.0;
const RIGHT: f32 = WIDTH - 60.0;
const TOP: f32 = 132.0;
const LINE: f32 = 40.0;
const PITCH: f32 = 104.0;
/// For a category's row.
const SHORT: f32 = 66.0;

/// The square with the code in it, where the rest starts beside it, and where the page's button is.
const CODE: [f32; 4] = [LEFT, 140.0, 400.0, 400.0];
const BESIDE: f32 = LEFT + 400.0 + 48.0;
const BUTTON: f32 = 930.0;

const HEAD: Style = Style::bold(38.0);
const LARGE: Style = Style::bold(30.0);
const PLAIN: Style = Style::regular(30.0);
const SMALL: Style = Style::regular(26.0);
const TINY: Style = Style::regular(22.0);

const NO_NETWORK: &str = "This TV isn't connected to a network. Connect it in the TV's own settings, to the same network \
                          as your phone, and then come back here.";

/// An address as a code for a phone's camera: rows of squares, true for dark.
pub type Code = Rc<Vec<Vec<bool>>>;

pub fn code(address: &str) -> Code {
    let code = QrCode::encode_text(address, QrCodeEcc::Medium).ok();
    let row = |code: &QrCode, y| (0..code.size()).map(|x| code.get_module(x, y)).collect();
    Rc::new(code.map(|code| (0..code.size()).map(|y| row(&code, y)).collect()).unwrap_or_default())
}

/// The page for phones.
#[derive(Clone, Debug, PartialEq)]
pub struct PhoneShown {
    /// The address and its code, if the TV's on a network.
    pub address: Option<(String, Code)>,
    /// The playlists that have been added since it opened.
    pub added: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsShown {
    title: String,
    about: Vec<String>,
    rows: Vec<Row>,
    at: usize,
    top: usize,
    visible: usize,
    pitch: f32,
    phone: Option<PhoneShown>,
    footer: Option<&'static str>,
}

/// Where the first row is, below so many lines.
fn first_row(about: usize) -> f32 {
    TOP + if about > 0 { LINE * about as f32 + 24.0 } else { 0.0 }
}

fn pitch(page: Page) -> f32 {
    if matches!(page, Page::Categories(_)) { SHORT } else { PITCH }
}

impl SettingsShown {
    pub fn of(settings: &Settings, facts: &Facts, phone: Option<PhoneShown>) -> SettingsShown {
        SettingsShown {
            title: settings.title(facts),
            about: settings.about(facts),
            rows: settings.rows(facts),
            at: settings.at(),
            top: settings.top(),
            visible: settings.visible(),
            pitch: pitch(settings.page()),
            phone: phone.filter(|_| settings.page() == Page::Phone),
            footer: (settings.page() == Page::Main).then_some(concat!("Tellycine ", env!("CARGO_PKG_VERSION"))),
        }
    }

    pub fn draw(&self, canvas: &mut Canvas) {
        canvas.fill([WIDTH, 0.0, 1920.0 - WIDTH, 1080.0], SHADE);
        canvas.fill([0.0, 0.0, WIDTH, 1080.0], SOLID);
        let title = canvas.shorten(HEAD, &self.title, RIGHT - LEFT);
        canvas.text(LEFT, 86.0, HEAD, TEXT, &title);
        if let Some(phone) = &self.phone {
            phone.draw(canvas);
            self.rows.iter().for_each(|row| button(canvas, &row.name));
            return;
        }
        for (i, line) in self.about.iter().enumerate() {
            let line = canvas.shorten(SMALL, line, RIGHT - LEFT);
            canvas.text(LEFT, TOP + 26.0 + i as f32 * LINE, SMALL, FAINT, &line);
        }
        let y = first_row(self.about.len());
        for (i, row) in self.rows.iter().enumerate().skip(self.top).take(self.visible) {
            let y = y + (i - self.top) as f32 * self.pitch;
            let draw = if self.pitch == SHORT { draw_short } else { draw_row };
            draw(canvas, row, y, i == self.at);
        }
        if let Some(footer) = self.footer {
            canvas.text(LEFT, 1030.0, TINY, FAINT, footer);
        }
    }
}

fn draw_row(canvas: &mut Canvas, row: &Row, y: f32, lit: bool) {
    let (strong, faint) = if lit { (ON_LIT, FAINT_ON_LIT) } else { (TEXT, FAINT) };
    if lit {
        canvas.round([LEFT - 24.0, y + 1.0, RIGHT - LEFT + 48.0, PITCH - 6.0], 14.0, LIT);
    }
    let value = canvas.text_before(RIGHT, y + 43.0, PLAIN, if lit { ON_LIT } else { ACCENT }, &row.value);
    let name = canvas.shorten(LARGE, &row.name, RIGHT - value - 30.0 - LEFT);
    let middle = if row.note.is_empty() { 60.0 } else { 43.0 };
    canvas.text(LEFT, y + middle, LARGE, strong, &name);
    let note = canvas.shorten(TINY, &row.note, RIGHT - LEFT);
    canvas.text(LEFT, y + 77.0, TINY, faint, &note);
}

/// A category, or something to do with all of them.
fn draw_short(canvas: &mut Canvas, row: &Row, y: f32, lit: bool) {
    let (strong, faint) = if lit { (ON_LIT, FAINT_ON_LIT) } else { (TEXT, FAINT) };
    if lit {
        canvas.round([LEFT - 24.0, y + 1.0, RIGHT - LEFT + 48.0, SHORT - 4.0], 12.0, LIT);
    }
    let mut left = LEFT;
    if let Some(tick) = row.tick {
        let (x, top) = (LEFT, y + 17.0);
        canvas.round([x, top, 30.0, 30.0], 7.0, if lit { ON_LIT } else { FAINT });
        canvas.round([x + 3.0, top + 3.0, 24.0, 24.0], 5.0, if lit { LIT } else { SOLID });
        if tick {
            canvas.round([x + 7.0, top + 7.0, 16.0, 16.0], 3.0, if lit { ON_LIT } else { ACCENT });
        }
        left += 54.0;
    } else {
        canvas.fill([LEFT, y + SHORT - 2.0, RIGHT - LEFT, 2.0], CHIP);
    }
    let value = canvas.text_before(RIGHT, y + 42.0, TINY, faint, &row.value);
    let name = canvas.shorten(PLAIN, &row.name, RIGHT - value - 24.0 - left);
    canvas.text(left, y + 43.0, PLAIN, if row.tick == Some(false) { faint } else { strong }, &name);
}

fn button(canvas: &mut Canvas, name: &str) {
    canvas.round([LEFT - 24.0, BUTTON, 220.0, 72.0], 14.0, LIT);
    let width = canvas.width(LARGE, name);
    canvas.text(LEFT - 24.0 + (220.0 - width) / 2.0, BUTTON + 46.0, LARGE, ON_LIT, name);
}

impl PhoneShown {
    fn draw(&self, canvas: &mut Canvas) {
        let Some((address, code)) = &self.address else {
            for (i, line) in canvas.wrap(PLAIN, NO_NETWORK, RIGHT - LEFT, 5).iter().enumerate() {
                canvas.text(LEFT, 170.0 + i as f32 * 44.0, PLAIN, TEXT, line);
            }
            return;
        };
        canvas.round(CODE, 20.0, [1.0, 1.0, 1.0, 1.0]);
        // With the space around it that cameras need, which is four squares.
        let square = CODE[2] / (code.len() as f32 + 8.0);
        for (y, row) in code.iter().enumerate() {
            let mut x = 0;
            for run in row.chunk_by(|a, b| a == b) {
                if run[0] {
                    let (left, top) = (CODE[0] + (x + 4) as f32 * square, CODE[1] + (y + 4) as f32 * square);
                    canvas.fill([left, top, run.len() as f32 * square, square], [0.0, 0.0, 0.0, 1.0]);
                }
                x += run.len();
            }
        }
        let steps = [
            "Put your phone on the same network as this TV.",
            "Scan the code with its camera, or open the address below in its browser.",
            "Fill in your playlist there, and tap Add to TV.",
        ];
        let mut y = 172.0;
        for (i, step) in steps.iter().enumerate() {
            canvas.text(BESIDE, y, LARGE, ACCENT, &(i + 1).to_string());
            for line in canvas.wrap(SMALL, step, RIGHT - BESIDE - 40.0, 4) {
                canvas.text(BESIDE + 40.0, y, SMALL, TEXT, &line);
                y += 36.0;
            }
            y += 24.0;
        }
        canvas.text(LEFT, 604.0, PLAIN, ACCENT, address);
        let note = "The page works for as long as this is open.";
        canvas.text(LEFT, 648.0, TINY, FAINT, note);
        for (i, name) in self.added.iter().rev().take(3).enumerate() {
            let y = 690.0 + i as f32 * 72.0;
            canvas.round([LEFT - 24.0, y, RIGHT - LEFT + 48.0, 62.0], 12.0, LATER);
            let line = canvas.shorten(SMALL, &format!("Added {name}"), RIGHT - LEFT);
            canvas.text(LEFT, y + 40.0, SMALL, TEXT, &line);
        }
    }
}

/// Has the highlight follow the pointer, and gives the key that a click there amounts to.
pub fn point(settings: &mut Settings, x: f32, y: f32, facts: &Facts, now: Instant) -> Option<Key> {
    if x >= WIDTH {
        return Some(Key::Back);
    }
    if settings.page() == Page::Phone {
        let on = (LEFT - 24.0..LEFT + 196.0).contains(&x) && (BUTTON..BUTTON + 72.0).contains(&y);
        return on.then_some(Key::Ok);
    }
    let row = ((y - first_row(settings.about(facts).len())) / pitch(settings.page())).floor();
    if !(0.0..settings.visible() as f32).contains(&row) {
        return None;
    }
    settings.point(settings.top() + row as usize, facts, now).then_some(Key::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{ROWS, TICKS};

    #[test]
    fn the_code_is_one_phones_can_read() {
        let code = code("http://192.168.0.10:41234/abcdefgh");
        assert_eq!((code.len(), code[0].len()), (29, 29));
        // The three corners that cameras look for start with a dark edge of seven.
        assert!(code[0][..7].iter().chain(&code[0][22..]).chain(&code[28][..7]).all(|dark| *dark));
        // Each square is wide enough to see from a sofa.
        assert!(CODE[2] / (code.len() as f32 + 8.0) > 10.0);
    }

    #[test]
    fn every_row_fits_on_the_screen() {
        assert!(first_row(0) + ROWS as f32 * PITCH <= 1000.0);
        // With what's said about a playlist, and what can be done with it.
        assert!(first_row(3) + 3.0 * PITCH <= 1000.0);
        assert!(first_row(1) + TICKS as f32 * SHORT <= 1000.0);
    }
}
