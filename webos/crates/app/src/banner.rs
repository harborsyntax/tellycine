//! What's drawn over the picture: the channel banner, numbers as they're typed, and messages.

use crate::look::{ACCENT, BACK, BLUE, CHIP, CLEAR, FAINT, LEFT, ON_NOW, RIGHT, SOLID, TEXT};
use crate::multi_view::MultiShown;
use crate::nerds;
use crate::settings_view::SettingsShown;
use crate::views::Shown;
use ui::{Canvas, Style};

const NAME: Style = Style::bold(64.0);
const LINE: Style = Style::regular(34.0);
const SMALL: Style = Style::regular(28.0);
const BADGE: Style = Style::bold(24.0);
const PROGRESS: f32 = 760.0;

/// A programme that's on.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub title: String,
    /// "19:00 – 20:00"
    pub times: String,
    /// How far through it is, in thousandths.
    pub progress: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Banner {
    pub number: Option<i64>,
    pub name: String,
    pub category: String,
    pub badges: Vec<String>,
    pub now: Option<Now>,
    /// When the next programme starts, and what it is.
    pub next: Option<(String, String)>,
    /// What's wrong, if anything is.
    pub trouble: Option<String>,
    pub previous: Option<String>,
    pub clock: String,
    pub opacity: f32,
}

/// Everything on screen. If it's the same as last time there's nothing to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    /// The channel list or the guide.
    pub browse: Shown,
    /// Two channels at once.
    pub multi: Option<MultiShown>,
    pub banner: Option<Banner>,
    pub typed: Option<(String, Option<String>)>,
    pub message: Option<String>,
    /// For when there's nothing to watch.
    pub notice: Option<(String, String)>,
    /// Over all of those.
    pub settings: Option<SettingsShown>,
    pub nerds: Vec<(&'static str, String)>,
}

impl Screen {
    pub fn draw(&self, canvas: &mut Canvas) {
        if let Some(multi) = &self.multi {
            multi.draw(canvas);
        }
        self.browse.draw(canvas);
        if let Some((title, more)) = &self.notice {
            canvas.fill([0.0, 0.0, 1920.0, 1080.0], SOLID);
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
        nerds::draw(&self.nerds, canvas);
        if let Some(settings) = &self.settings {
            settings.draw(canvas);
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
            // Out of the way of what's at the top of the list and guide.
            let open = self.browse.is_open() || self.settings.is_some();
            let (y, colour) = if open { (948.0, ON_NOW) } else { (64.0, BACK) };
            canvas.round([(1920.0 - width) / 2.0, y, width, 84.0], 20.0, colour);
            canvas.text((1920.0 - width) / 2.0 + 40.0, y + 54.0, LINE, TEXT, message);
        }
    }
}

impl Banner {
    fn draw(&self, canvas: &mut Canvas) {
        canvas.shade([0.0, 590.0, 1920.0, 200.0], CLEAR, BACK);
        canvas.fill([0.0, 790.0, 1920.0, 290.0], BACK);

        let category = canvas.shorten(SMALL, &self.category, RIGHT - LEFT);
        canvas.text(LEFT, 826.0, SMALL, FAINT, &category);
        let clock = canvas.text_before(RIGHT, 896.0, Style::regular(48.0), TEXT, &self.clock);
        let mut x = LEFT;
        if let Some(number) = self.number {
            x += canvas.text(x, 896.0, NAME, ACCENT, &number.to_string()) + 32.0;
        }
        let name = canvas.shorten(NAME, &self.name, RIGHT - clock - 60.0 - x);
        canvas.text(x, 896.0, NAME, TEXT, &name);

        let mut right = RIGHT;
        for badge in self.badges.iter().rev() {
            let width = canvas.width(BADGE, badge) + 28.0;
            canvas.round([right - width, 928.0, width, 40.0], 8.0, CHIP);
            canvas.text(right - width + 14.0, 957.0, BADGE, TEXT, badge);
            right -= width + 12.0;
        }
        let room = right - 40.0 - LEFT;
        if let Some(trouble) = &self.trouble {
            let trouble = canvas.shorten(LINE, trouble, room);
            canvas.text(LEFT, 958.0, LINE, ACCENT, &trouble);
        } else if let Some(now) = &self.now {
            let times = canvas.width(SMALL, &now.times) + 28.0;
            let title = canvas.shorten(Style::bold(36.0), &now.title, room - times);
            let width = canvas.text(LEFT, 958.0, Style::bold(36.0), TEXT, &title);
            canvas.text(LEFT + width + 28.0, 958.0, SMALL, FAINT, &now.times);
            canvas.round([LEFT, 978.0, PROGRESS, 6.0], 3.0, CHIP);
            canvas.round([LEFT, 978.0, PROGRESS * now.progress as f32 / 1000.0, 6.0], 3.0, ACCENT);
        }
        let mut room = RIGHT - LEFT;
        if let Some(previous) = &self.previous {
            let previous = canvas.shorten(SMALL, previous, 520.0);
            let width = canvas.text_before(RIGHT, 1030.0, SMALL, FAINT, &previous);
            canvas.round([RIGHT - width - 32.0, 1011.0, 18.0, 18.0], 9.0, BLUE);
            room -= width + 80.0;
        }
        if let Some((time, title)) = &self.next {
            let width = canvas.text(LEFT, 1030.0, SMALL, FAINT, time) + 20.0;
            let title = canvas.shorten(SMALL, title, room - width);
            canvas.text(LEFT + width, 1030.0, SMALL, TEXT, &title);
        }
    }
}
