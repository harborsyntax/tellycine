//! What's drawn over the picture: the channel banner, numbers as they're typed, and messages.

use ui::{Canvas, Colour, Style};

const BACK: Colour = [0.067, 0.051, 0.035, 0.94];
const CLEAR: Colour = [0.067, 0.051, 0.035, 0.0];
const CHIP: Colour = [1.0, 1.0, 1.0, 0.14];
const ACCENT: Colour = [1.0, 0.725, 0.32, 1.0];
const TEXT: Colour = [0.95, 0.92, 0.88, 1.0];
const FAINT: Colour = [0.78, 0.74, 0.69, 1.0];
const BLUE: Colour = [0.25, 0.5, 1.0, 1.0];

const LEFT: f32 = 96.0;
const RIGHT: f32 = 1920.0 - LEFT;
const NAME: Style = Style::bold(64.0);
const LINE: Style = Style::regular(34.0);
const SMALL: Style = Style::regular(28.0);
const BADGE: Style = Style::bold(24.0);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Banner {
    pub number: Option<i64>,
    pub name: String,
    pub category: String,
    pub badges: Vec<String>,
    /// What's wrong, if anything is.
    pub trouble: Option<String>,
    pub previous: Option<String>,
    pub clock: String,
    pub opacity: f32,
}

/// Everything on screen. If it's the same as last time there's nothing to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub banner: Option<Banner>,
    pub typed: Option<(String, Option<String>)>,
    pub message: Option<String>,
    /// For when there's nothing to watch.
    pub notice: Option<(String, String)>,
}

impl Screen {
    pub fn draw(&self, canvas: &mut Canvas) {
        if let Some((title, more)) = &self.notice {
            canvas.fill([0.0, 0.0, 1920.0, 1080.0], [BACK[0], BACK[1], BACK[2], 1.0]);
            for (y, style, colour, text) in [(530.0, NAME, TEXT, title), (600.0, LINE, FAINT, more)] {
                let text = canvas.shorten(style, text, RIGHT - LEFT);
                let width = canvas.width(style, &text);
                canvas.text((1920.0 - width) / 2.0, y, style, colour, &text);
            }
        }
        if let Some(banner) = &self.banner {
            canvas.opacity = banner.opacity;
            banner.draw(canvas);
            canvas.opacity = 1.0;
        }
        if let Some((typed, name)) = &self.typed {
            let name = name.as_deref().map(|name| canvas.shorten(LINE, name, 640.0)).unwrap_or_default();
            let (digits, space) = (canvas.width(NAME, typed), if name.is_empty() { 0.0 } else { 28.0 });
            let width = digits + space + canvas.width(LINE, &name) + 64.0;
            canvas.round([RIGHT - width, 64.0, width, 104.0], 20.0, BACK);
            canvas.text(RIGHT - width + 32.0, 138.0, NAME, ACCENT, typed);
            canvas.text_before(RIGHT - 32.0, 134.0, LINE, TEXT, &name);
        }
        if let Some(message) = &self.message {
            let width = canvas.width(LINE, message) + 80.0;
            canvas.round([(1920.0 - width) / 2.0, 64.0, width, 84.0], 20.0, BACK);
            canvas.text((1920.0 - width) / 2.0 + 40.0, 118.0, LINE, TEXT, message);
        }
    }
}

impl Banner {
    fn draw(&self, canvas: &mut Canvas) {
        canvas.shade([0.0, 640.0, 1920.0, 200.0], CLEAR, BACK);
        canvas.fill([0.0, 840.0, 1920.0, 240.0], BACK);

        let clock = canvas.text_before(RIGHT, 910.0, Style::regular(48.0), TEXT, &self.clock);
        let mut x = LEFT;
        if let Some(number) = self.number {
            x += canvas.text(x, 910.0, NAME, ACCENT, &number.to_string()) + 32.0;
        }
        let name = canvas.shorten(NAME, &self.name, RIGHT - clock - 60.0 - x);
        canvas.text(x, 910.0, NAME, TEXT, &name);

        let mut right = RIGHT;
        for badge in self.badges.iter().rev() {
            let width = canvas.width(BADGE, badge) + 28.0;
            canvas.round([right - width, 940.0, width, 40.0], 8.0, CHIP);
            canvas.text(right - width + 14.0, 969.0, BADGE, TEXT, badge);
            right -= width + 12.0;
        }
        let (colour, line) = match &self.trouble {
            Some(trouble) => (ACCENT, trouble),
            None => (FAINT, &self.category),
        };
        let line = canvas.shorten(LINE, line, right - 40.0 - LEFT);
        canvas.text(LEFT, 972.0, LINE, colour, &line);
        if let Some(previous) = &self.previous {
            canvas.round([LEFT, 1009.0, 18.0, 18.0], 9.0, BLUE);
            let previous = canvas.shorten(SMALL, previous, 900.0);
            canvas.text(LEFT + 32.0, 1028.0, SMALL, FAINT, &previous);
        }
    }
}
