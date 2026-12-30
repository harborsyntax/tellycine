//! How the channel list, the guide, the categories and a channel's options look, and what's where on
//! them for the pointer.

use crate::browse::{Browse, Choice, GUIDE_ROWS, Item, LIST_ROWS, MENU_ROWS, Options, View, WINDOW, World};
use crate::channels::List;
use crate::guide::{Programme, Schedule};
use crate::library::crowd;
use crate::logos::{Badge, Shown as Logo};
use crate::look::{
    ACCENT, BACK, CHIP, FAINT, FAINT_ON_LIT, LATER, LEFT, LIGHT_TILE, LIT, ON_LIT, ON_NOW, RIGHT, SHADE, SOLID, TEXT,
    TILE, UNKNOWN,
};
use crate::times::{MINUTE, clock, day, half_hour, span};
use platform::keys::Key;
use ui::{Canvas, Style};

/// Where the picture goes while the guide's open.
pub const MINI: [f32; 4] = [1344.0, 48.0, 480.0, 270.0];

const GUIDE_TOP: f32 = 372.0;
const GUIDE_PITCH: f32 = 88.0;
/// Where programmes start, and how many seconds there are to a pixel.
const LANE: f32 = 564.0;
const SECONDS: f32 = WINDOW as f32 / (RIGHT - LANE);

const MENU_WIDTH: f32 = 600.0;
const MENU_TOP: f32 = 132.0;
const MENU_PITCH: f32 = 66.0;

const LIST_WIDTH: f32 = 800.0;
const LIST_TOP: f32 = 124.0;
const LIST_PITCH: f32 = 86.0;

const ITEM_PITCH: f32 = 76.0;

/// A logo's box, which has a little more room than `store::logos::ROOM`.
const LOGO: (f32, f32) = (84.0, 58.0);

const HEAD: Style = Style::bold(38.0);
const LARGE: Style = Style::bold(30.0);
const PLAIN: Style = Style::regular(30.0);
const SMALL: Style = Style::regular(26.0);
/// A channel's name on two lines.
const NAME: Style = Style::bold(25.0);
const TINY: Style = Style::regular(22.0);

/// What a programme's highlight or gap says when nothing's known.
const NOTHING: &str = "No information";

const ARRANGE: &str = "Sort and filter";
const BY_NAME: &str = "A–Z";

/// A channel's row.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    /// How many rows it is from the top, which has a fraction while they glide.
    place: f32,
    number: Option<i64>,
    name: String,
    /// If they're shown.
    logo: Option<Badge>,
    favourite: bool,
    playing: bool,
    lit: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct ListShown {
    name: String,
    clock: String,
    /// With what's on, and how far through it is in thousandths.
    rows: Vec<(Row, Option<(String, i64)>)>,
}

#[derive(Clone, Debug, PartialEq)]
struct GuideShown {
    list: String,
    clock: String,
    channel: String,
    programme: Option<Programme>,
    /// "Today · 19:00 – 20:00 · News"
    times: String,
    /// The left edge, and now.
    left: f64,
    time: i64,
    /// Where the highlight is, in time.
    when: i64,
    rows: Vec<(Row, Option<Schedule>)>,
    pictures: Vec<Picture>,
    /// What OK does, if it isn't what it usually does.
    hint: Option<String>,
}

/// A picture that shows through the guide.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub area: [f32; 4],
    /// Said where it would be, if something's wrong with it.
    pub trouble: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct MenuShown {
    title: &'static str,
    rows: Vec<Line>,
}

/// A row of the menu.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    /// As in `Row`.
    place: f32,
    name: String,
    beside: String,
    lit: bool,
    used: bool,
    /// Whether it's a different kind of thing from the one above.
    apart: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct OptionsShown {
    channel: String,
    programme: Option<Programme>,
    times: String,
    items: Vec<String>,
    at: usize,
}

/// A programme in the guide, or a gap.
struct Cell<'a> {
    y: f32,
    start: i64,
    stop: i64,
    lit: bool,
    colour: ui::Colour,
    title: &'a str,
    /// For a programme.
    times: Option<String>,
}

/// Everything there is to draw. If it's the same as last time there's no need to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    list: Option<ListShown>,
    guide: Option<GuideShown>,
    menu: Option<MenuShown>,
    options: Option<OptionsShown>,
}

/// How far through a programme is, in thousandths, to about the width of a pixel.
pub fn progress(programme: &Programme, time: i64) -> i64 {
    let length = (programme.stop - programme.start).max(1);
    ((time - programme.start) * 250 / length).clamp(0, 250) * 4
}

fn times(programme: &Programme, time: i64) -> String {
    let mut out = format!("{}  ·  {}", day(programme.start, time), span(programme.start, programme.stop));
    if let Some(category) = &programme.category {
        out += "  ·  ";
        out += category;
    }
    out
}

pub fn title(programme: &Programme) -> &str {
    if programme.title.is_empty() { "No title" } else { &programme.title }
}

/// What a row of the menu says, what's beside it, and whether it's in use.
fn line(choice: Choice, list: List, w: World) -> (String, String, bool) {
    let arranged = w.channels.arranged();
    let sort = |what: &str, by_name| (what.to_owned(), if by_name { BY_NAME } else { "Provider order" }.into(), false);
    match choice {
        Choice::Settings => ("Settings".into(), String::new(), false),
        Choice::Playlist(playlist, count) => {
            let name = playlist.map_or(Some("All playlists"), |id| w.channels.playlist(id)).unwrap_or_default();
            (name.into(), crowd(count), playlist == list.playlist)
        }
        Choice::Arrange => {
            let on = [
                (arranged.categories_by_name || arranged.channels_by_name, BY_NAME),
                (arranged.with_guide, "filtered"),
            ];
            let on: Vec<&str> = on.into_iter().filter(|(on, _)| *on).map(|(_, name)| name).collect();
            (ARRANGE.into(), on.join(", "), false)
        }
        Choice::List(own, count) => (w.channels.name(own).into(), crowd(count), own == list),
        Choice::CategoriesByName => sort("Categories", arranged.categories_by_name),
        Choice::ChannelsByName => sort("Channels", arranged.channels_by_name),
        Choice::WithGuide => ("Only with a guide".into(), if arranged.with_guide { "On" } else { "Off" }.into(), false),
    }
}

impl Shown {
    /// `pictures` are for the guide, and so is `hint`: what OK does there, if it isn't what it usually does.
    pub fn of(browse: &Browse, w: World, pictures: Vec<Picture>, hint: Option<String>) -> Shown {
        let mut out = Shown::default();
        if !browse.is_open() {
            return out;
        }
        let count = if browse.view == Some(View::Guide) { GUIDE_ROWS } else { LIST_ROWS };
        let (first, lit) = (browse.top.at as usize, browse.lit());
        let rows = (first..(first + count + 1).min(browse.rows.len())).filter_map(|i| {
            let (at, channel) = (browse.rows[i], w.channels.get(browse.rows[i])?);
            let row = Row {
                place: i as f32 - browse.top.at,
                number: w.channels.number(at),
                name: channel.name.clone(),
                logo: w.logos.of(&channel.name, channel.logo.as_ref()),
                favourite: w.channels.is_favourite(at),
                playing: w.watching == Some(at),
                lit: i == lit,
            };
            Some((row, channel))
        });
        let list = match w.channels.from(browse.list) {
            Some(playlist) => format!("{}  ·  {playlist}", w.channels.name(browse.list)),
            None => w.channels.name(browse.list).to_owned(),
        };
        match browse.view {
            Some(View::List) => {
                let on = |channel| {
                    let now = w.guide.now(channel, w.time).0?;
                    Some((title(now).to_owned(), progress(now, w.time)))
                };
                let rows = rows.map(|(row, channel)| (row, on(channel))).collect();
                out.list = Some(ListShown { name: list, clock: clock(w.time), rows });
            }
            Some(View::Guide) => {
                let programme = browse.highlighted(w).and_then(|spot| spot.programme);
                let name = browse.channel().and_then(|at| w.channels.get(at)).map(|c| c.name.clone());
                out.guide = Some(GuideShown {
                    list,
                    clock: clock(w.time),
                    channel: name.unwrap_or_default(),
                    times: match &programme {
                        Some(programme) => times(programme, w.time),
                        None => format!("{}  ·  {}", day(browse.when(w), w.time), clock(browse.when(w))),
                    },
                    programme,
                    left: browse.base as f64 + f64::from(browse.left.at),
                    // To about the width of a pixel.
                    time: w.time - w.time.rem_euclid(5),
                    when: browse.when(w) - browse.when(w).rem_euclid(5),
                    rows: rows.map(|(row, channel)| (row, w.guide.of(channel).cloned())).collect(),
                    pictures,
                    hint,
                });
            }
            None => {}
        }
        if let Some(menu) = &browse.menu {
            let first = menu.top.at as usize;
            let rows = (first..(first + MENU_ROWS + 1).min(menu.choices.len())).map(|i| {
                let choice = menu.choices[i];
                let (name, beside, used) = line(choice, browse.list, w);
                let above = i.checked_sub(1).map(|above| menu.choices[above]);
                let apart = matches!(
                    (above, choice),
                    (Some(Choice::Settings), _) | (Some(Choice::Playlist(..)), Choice::Arrange)
                );
                Line { place: i as f32 - menu.top.at, name, beside, lit: i == menu.at, used, apart }
            });
            let title = if menu.arranging { ARRANGE } else { "Categories" };
            out.menu = Some(MenuShown { title, rows: rows.collect() });
        }
        if let Some(Options { channel, programme, items, at }) = &browse.options {
            out.options = Some(OptionsShown {
                channel: w.channels.get(*channel).map(|c| c.name.clone()).unwrap_or_default(),
                times: programme.as_ref().map(|p| times(p, w.time)).unwrap_or_default(),
                programme: programme.clone(),
                items: items.iter().map(|item| option(*item, *channel, w)).collect(),
                at: *at,
            });
        }
        out
    }

    pub fn is_open(&self) -> bool {
        self.list.is_some() || self.guide.is_some()
    }

    pub fn draw(&self, canvas: &mut Canvas) {
        if let Some(guide) = &self.guide {
            guide.draw(canvas);
        }
        if let Some(list) = &self.list {
            list.draw(canvas, if self.menu.is_some() { MENU_WIDTH } else { 0.0 });
        }
        if let Some(menu) = &self.menu {
            if self.guide.is_some() {
                canvas.fill([MENU_WIDTH, 0.0, 1920.0 - MENU_WIDTH, 1080.0], SHADE);
            }
            menu.draw(canvas);
        }
        if let Some(options) = &self.options {
            canvas.fill([0.0, 0.0, 1920.0, 1080.0], SHADE);
            options.draw(canvas);
        }
    }
}

/// Draws a channel's logo, or its initials, with its box's corner here.
fn draw_logo(canvas: &mut Canvas, x: f32, y: f32, badge: &Badge) {
    let area = [x, y, LOGO.0, LOGO.1];
    let dark = matches!(badge.logo, Some(Logo { dark: true, .. }));
    canvas.round(area, 8.0, if dark { LIGHT_TILE } else { TILE });
    match &badge.logo {
        Some(logo) => canvas.picture(area, &logo.picture),
        None => {
            let width = canvas.width(SMALL, &badge.letters);
            canvas.text(x + (LOGO.0 - width) / 2.0, y + 38.0, SMALL, FAINT, &badge.letters);
        }
    }
}

impl ListShown {
    fn draw(&self, canvas: &mut Canvas, from: f32) {
        canvas.fill([from, 0.0, LIST_WIDTH, 1080.0], BACK);
        let left = if from > 0.0 { from + 40.0 } else { LEFT };
        let right = from + LIST_WIDTH - 40.0;
        let clock = canvas.text_before(right, 86.0, PLAIN, FAINT, &self.clock);
        let name = canvas.shorten(HEAD, &self.name, right - clock - 40.0 - left);
        canvas.text(left, 86.0, HEAD, TEXT, &name);
        canvas.clip(Some([from, LIST_TOP - 6.0, LIST_WIDTH, 1086.0 - LIST_TOP]));
        for (row, on) in &self.rows {
            let y = LIST_TOP + row.place * LIST_PITCH;
            if row.lit {
                canvas.round([left - 24.0, y + 1.0, right - left + 48.0, LIST_PITCH - 4.0], 14.0, LIT);
            }
            let (strong, faint) = if row.lit { (ON_LIT, FAINT_ON_LIT) } else { (TEXT, FAINT) };
            if let Some(number) = row.number {
                canvas.text(left, y + 36.0, SMALL, faint, &number.to_string());
            }
            let start = left + 96.0 + if row.logo.is_some() { LOGO.0 + 18.0 } else { 0.0 };
            if let Some(logo) = &row.logo {
                draw_logo(canvas, left + 96.0, y + (LIST_PITCH - 2.0 - LOGO.1) / 2.0, logo);
            }
            let end = if row.favourite { right - 40.0 } else { right };
            if row.favourite {
                canvas.heart(right - 26.0, y + 14.0, 26.0, if row.lit { ON_LIT } else { ACCENT });
            }
            let name = canvas.shorten(LARGE, &row.name, end - start);
            canvas.text(start, y + 37.0, LARGE, if row.playing && !row.lit { ACCENT } else { strong }, &name);
            if let Some((title, progress)) = on {
                let title = canvas.shorten(SMALL, title, right - 150.0 - start);
                canvas.text(start, y + 69.0, SMALL, faint, &title);
                let (track, bar) = if row.lit { ([0.0, 0.0, 0.0, 0.18], ON_LIT) } else { (CHIP, ACCENT) };
                canvas.fill([right - 120.0, y + 58.0, 120.0, 4.0], track);
                canvas.fill([right - 120.0, y + 58.0, 120.0 * *progress as f32 / 1000.0, 4.0], bar);
            }
        }
        canvas.clip(None);
    }
}

impl MenuShown {
    fn draw(&self, canvas: &mut Canvas) {
        canvas.fill([0.0, 0.0, MENU_WIDTH, 1080.0], SOLID);
        canvas.text(LEFT, 86.0, HEAD, TEXT, self.title);
        canvas.clip(Some([0.0, MENU_TOP - 6.0, MENU_WIDTH, 1086.0 - MENU_TOP]));
        for Line { place, name, beside, lit, used, apart } in &self.rows {
            let y = MENU_TOP + place * MENU_PITCH;
            let right = MENU_WIDTH - 44.0;
            if *apart {
                canvas.fill([LEFT, y - 2.0, right - LEFT, 2.0], CHIP);
            }
            if *lit {
                canvas.round([LEFT - 24.0, y + 1.0, MENU_WIDTH - LEFT, MENU_PITCH - 4.0], 12.0, LIT);
            }
            let beside = canvas.shorten(TINY, beside, 180.0);
            let faint = if *lit { FAINT_ON_LIT } else { FAINT };
            let width = canvas.text_before(right, y + 42.0, TINY, faint, &beside);
            let name = canvas.shorten(PLAIN, name, right - width - 24.0 - LEFT);
            let colour = match (lit, used) {
                (true, _) => ON_LIT,
                (false, true) => ACCENT,
                (false, false) => TEXT,
            };
            canvas.text(LEFT, y + 43.0, PLAIN, colour, &name);
        }
        canvas.clip(None);
    }
}

/// What one of the options says.
fn option(item: Item, channel: usize, w: World) -> String {
    let sound = |which: Option<usize>| which.and_then(|which| w.sounds.get(which)).map_or("", String::as_str);
    match item {
        Item::Watch if w.picking => "Show in multi-view".into(),
        Item::Watch => "Watch this channel".into(),
        Item::Multi => match w.watching.filter(|watching| *watching != channel).and_then(|at| w.channels.get(at)) {
            Some(watching) => format!("Multi-view with {}", watching.name),
            None => "Multi-view".into(),
        },
        Item::Favourite if w.channels.is_favourite(channel) => "Remove from favourites".into(),
        Item::Favourite => "Add to favourites".into(),
        Item::Sounds => format!("Sound: {}", sound(w.sound)),
        Item::Sound(which) if w.sound == Some(which) => format!("{} (playing)", sound(Some(which))),
        Item::Sound(which) => sound(Some(which)).into(),
        Item::Nerds if w.nerds => "Hide stats for nerds".into(),
        Item::Nerds => "Stats for nerds".into(),
        Item::Settings => "Settings".into(),
    }
}

/// The options' box, and where the first of them is.
fn options_box(programme: bool, items: usize) -> ([f32; 4], f32) {
    let items = ITEM_PITCH * items as f32;
    let height = if programme { 628.0 } else { 148.0 } + items;
    let top = (1080.0 - height) / 2.0;
    ([420.0, top, 1080.0, height], top + height - 28.0 - items)
}

impl OptionsShown {
    fn draw(&self, canvas: &mut Canvas) {
        let ([x, y, w, h], first) = options_box(self.programme.is_some(), self.items.len());
        canvas.round([x, y, w, h], 28.0, SOLID);
        let (left, room) = (x + 52.0, w - 104.0);
        let channel = canvas.shorten(LARGE, &self.channel, room);
        canvas.text(left, y + 72.0, LARGE, ACCENT, &channel);
        if let Some(programme) = &self.programme {
            let name = canvas.shorten(Style::bold(44.0), title(programme), room);
            canvas.text(left, y + 134.0, Style::bold(44.0), TEXT, &name);
            let times = canvas.shorten(SMALL, &self.times, room);
            canvas.text(left, y + 182.0, SMALL, FAINT, &times);
            let about = programme.description.as_deref().unwrap_or_default();
            for (i, line) in canvas.wrap(PLAIN, about, room, 9).iter().enumerate() {
                canvas.text(left, y + 242.0 + i as f32 * 40.0, PLAIN, TEXT, line);
            }
        }
        for (i, item) in self.items.iter().enumerate() {
            let y = first + i as f32 * ITEM_PITCH;
            let lit = i == self.at;
            canvas.round([left - 20.0, y, room + 40.0, ITEM_PITCH - 8.0], 14.0, if lit { LIT } else { LATER });
            let item = canvas.shorten(PLAIN, item, room);
            canvas.text(left + 8.0, y + 44.0, PLAIN, if lit { ON_LIT } else { TEXT }, &item);
        }
    }
}

impl GuideShown {
    /// Where a time is, across the screen.
    fn x(&self, time: i64) -> f32 {
        LANE + ((time as f64 - self.left) / f64::from(SECONDS)) as f32
    }

    fn draw(&self, canvas: &mut Canvas) {
        // Around the pictures, which show through.
        let holes: Vec<[f32; 4]> = self.pictures.iter().map(|picture| picture.area).collect();
        canvas.fill_around(&holes, SOLID);
        for Picture { area: [x, y, w, h], trouble } in &self.pictures {
            let Some(trouble) = trouble else { continue };
            canvas.fill([*x, *y, *w, *h], [0.0, 0.0, 0.0, 1.0]);
            let margin = w / 16.0;
            for (i, line) in canvas.wrap(TINY, trouble, w - margin * 2.0, 4).iter().enumerate() {
                canvas.text(x + margin, y + margin + 26.0 + i as f32 * 30.0, TINY, ACCENT, line);
            }
        }
        self.draw_header(canvas, MINI[0] - 48.0);

        // Times.
        let list = canvas.shorten(SMALL, &self.list, LANE - LEFT - 40.0);
        canvas.text(LEFT, 352.0, SMALL, FAINT, &list);
        canvas.clip(Some([LANE, 322.0, RIGHT - LANE, 758.0]));
        let end = self.left as i64 + WINDOW;
        let mut time = half_hour(self.left as i64);
        while time < end {
            let text = clock(time);
            let text = if text == "00:00" { format!("{} {text}", day(time, self.time)) } else { text };
            canvas.text(self.x(time) + 8.0, 352.0, SMALL, FAINT, &text);
            time += 30 * MINUTE;
        }

        canvas.clip(Some([0.0, GUIDE_TOP - 4.0, LANE, 1084.0 - GUIDE_TOP]));
        for (row, _) in &self.rows {
            let y = GUIDE_TOP + row.place * GUIDE_PITCH;
            if let Some(number) = row.number {
                canvas.text(LEFT, y + 52.0, TINY, FAINT, &number.to_string());
            }
            let (mut start, end) = (LEFT + 80.0, LANE - 20.0 - if row.favourite { 36.0 } else { 0.0 });
            if let Some(logo) = &row.logo {
                draw_logo(canvas, start, y + (GUIDE_PITCH - 4.0 - LOGO.1) / 2.0, logo);
                start += LOGO.0 + 16.0;
            }
            let colour = if row.playing { ACCENT } else { TEXT };
            if row.logo.is_none() || canvas.width(LARGE, &row.name) <= end - start {
                let name = canvas.shorten(LARGE, &row.name, end - start);
                canvas.text(start, y + 53.0, LARGE, colour, &name);
            } else {
                let lines = canvas.wrap(NAME, &row.name, end - start, 2);
                let first = if lines.len() > 1 { 38.0 } else { 52.0 };
                for (i, line) in lines.iter().enumerate() {
                    canvas.text(start, y + first + i as f32 * 30.0, NAME, colour, line);
                }
            }
            if row.favourite {
                canvas.heart(LANE - 44.0, y + 30.0, 24.0, ACCENT);
            }
        }
        canvas.clip(Some([LANE, GUIDE_TOP - 4.0, RIGHT - LANE, 1084.0 - GUIDE_TOP]));
        let mut cells = Vec::new();
        self.rows.iter().for_each(|(row, schedule)| self.cells(row, schedule.as_deref(), &mut cells));
        cells.iter().for_each(|cell| self.draw_cell(canvas, cell));
        // Behind the words, so they can still be read.
        canvas.fill([self.x(self.time) - 1.5, GUIDE_TOP - 4.0, 3.0, 1084.0 - GUIDE_TOP], ACCENT);
        cells.iter().for_each(|cell| self.draw_words(canvas, cell));
        canvas.clip(None);
    }

    fn draw_header(&self, canvas: &mut Canvas, right: f32) {
        let clock = canvas.text_before(right, 84.0, HEAD, FAINT, &self.clock);
        let channel = canvas.shorten(LARGE, &self.channel, right - clock - 40.0 - LEFT);
        canvas.text(LEFT, 84.0, LARGE, ACCENT, &channel);
        let room = right - LEFT;
        let name = self.programme.as_ref().map_or(NOTHING, title);
        let name = canvas.shorten(Style::bold(48.0), name, room);
        canvas.text(LEFT, 144.0, Style::bold(48.0), TEXT, &name);
        let times = canvas.shorten(SMALL, &self.times, room);
        canvas.text(LEFT, 188.0, SMALL, FAINT, &times);
        let about = self.programme.as_ref().and_then(|p| p.description.as_deref()).unwrap_or_default();
        let lines = if self.hint.is_some() { 1 } else { 3 };
        for (i, line) in canvas.wrap(SMALL, about, room, lines).iter().enumerate() {
            canvas.text(LEFT, 230.0 + i as f32 * 34.0, SMALL, TEXT, line);
        }
        if let Some(hint) = &self.hint {
            let hint = canvas.shorten(LARGE, hint, room - 48.0);
            let width = canvas.width(LARGE, &hint) + 48.0;
            canvas.round([LEFT, 250.0, width, 56.0], 14.0, ON_NOW);
            canvas.text(LEFT + 24.0, 288.0, LARGE, TEXT, &hint);
        }
    }

    /// What's in a row, whether that's programmes or gaps.
    fn cells<'a>(&self, row: &Row, schedule: Option<&'a [Programme]>, cells: &mut Vec<Cell<'a>>) {
        let (from, to) = (self.left as i64, self.left as i64 + WINDOW + 1);
        let y = GUIDE_TOP + row.place * GUIDE_PITCH;
        let lit = |start: i64, stop: i64| row.lit && (start..stop).contains(&self.when);
        let gap =
            |start, stop, title| Cell { y, start, stop, lit: lit(start, stop), colour: UNKNOWN, title, times: None };
        let Some(all) = schedule else {
            // Being read, which is over before anyone would read anything here.
            cells.push(gap(i64::MIN, i64::MAX, ""));
            return;
        };
        let first = all.partition_point(|p| p.stop <= from);
        let mut reached = first.checked_sub(1).map_or(i64::MIN, |i| all[i].stop);
        for programme in all[first..].iter().take_while(|p| p.start < to) {
            let (start, stop) = (programme.start, programme.stop);
            if start > reached {
                cells.push(gap(reached, start, NOTHING));
            }
            let colour = if (start..stop).contains(&self.time) { ON_NOW } else { LATER };
            let times = Some(span(start, stop));
            cells.push(Cell { y, start, stop, lit: lit(start, stop), colour, title: title(programme), times });
            reached = stop;
        }
        if reached < to {
            let next = all.get(all.partition_point(|p| p.start < reached)).map_or(i64::MAX, |p| p.start);
            cells.push(gap(reached, next, NOTHING));
        }
    }

    /// A cell's edges, not much further than the grid's however long it is.
    fn edges(&self, cell: &Cell) -> (f32, f32) {
        (self.x(cell.start).max(LANE - 40.0), self.x(cell.stop).min(RIGHT + 40.0))
    }

    fn draw_cell(&self, canvas: &mut Canvas, cell: &Cell) {
        let (left, right) = self.edges(cell);
        let colour = if cell.lit { LIT } else { cell.colour };
        canvas.round([left + 2.0, cell.y, right - left - 4.0, GUIDE_PITCH - 4.0], 10.0, colour);
    }

    fn draw_words(&self, canvas: &mut Canvas, cell: &Cell) {
        let (left, right) = self.edges(cell);
        // Its name stays in sight when its start isn't.
        let start = left.max(LANE - 4.0) + 16.0;
        // In steps, so a name isn't shortened anew for every pixel it glides by.
        let room = ((right - start - 12.0) / 12.0).floor() * 12.0;
        if room < 36.0 || cell.title.is_empty() {
            return;
        }
        let (strong, faint) = if cell.lit { (ON_LIT, FAINT_ON_LIT) } else { (TEXT, FAINT) };
        let title = canvas.shorten(SMALL, cell.title, room);
        let Some(times) = &cell.times else {
            canvas.text(start, cell.y + 52.0, SMALL, faint, &title);
            return;
        };
        canvas.text(start, cell.y + 37.0, SMALL, strong, &title);
        let times = canvas.shorten(TINY, times, room);
        canvas.text(start, cell.y + 66.0, TINY, faint, &times);
    }
}

/// Has the highlight follow the pointer, and gives the key that a click there amounts to.
pub fn point(browse: &mut Browse, x: f32, y: f32, w: World) -> Option<Key> {
    if let Some(options) = &browse.options {
        let ([left, _, width, _], first) = options_box(options.programme.is_some(), options.items.len());
        let item = (y - first) / ITEM_PITCH;
        if !(left..left + width).contains(&x) || !(0.0..options.items.len() as f32).contains(&item) {
            return Some(Key::Back);
        }
        browse.point_option(item as usize, w);
        return Some(Key::Ok);
    }
    if browse.menu.is_some() {
        if x >= MENU_WIDTH {
            return Some(Key::Right);
        }
        let on = y >= MENU_TOP && browse.point_menu((y - MENU_TOP) / MENU_PITCH, w);
        return on.then_some(Key::Ok);
    }
    let on = match browse.view? {
        View::List if x >= LIST_WIDTH => return Some(Key::Back),
        // The name of the list opens the others.
        View::List if y < LIST_TOP => return Some(Key::Left),
        View::List => browse.point((y - LIST_TOP) / LIST_PITCH, None, w),
        View::Guide if y < GUIDE_TOP => {
            let [left, top, width, height] = MINI;
            let mini = (left..left + width).contains(&x) && (top..top + height).contains(&y);
            let name = x < LANE && y > top + height;
            return if mini { Some(Key::Guide) } else { name.then_some(Key::Back) };
        }
        View::Guide => {
            let time = browse.base + browse.left.at as i64 + ((x - LANE).max(0.0) * SECONDS) as i64;
            browse.point((y - GUIDE_TOP) / GUIDE_PITCH, Some(if x < LANE { w.time } else { time }), w)
        }
    };
    on.then_some(Key::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_goes_from_nothing_to_all_of_it() {
        let programme = crate::guide::tests::programme(1000, 2000, "x");
        assert_eq!([900, 1000, 1500, 2000, 9000].map(|time| progress(&programme, time)), [0, 0, 500, 1000, 1000]);
    }

    #[test]
    fn everything_fits_on_the_screen() {
        let ends = [
            GUIDE_TOP + GUIDE_PITCH * GUIDE_ROWS as f32,
            LIST_TOP + LIST_PITCH * LIST_ROWS as f32,
            MENU_TOP + MENU_PITCH * MENU_ROWS as f32,
        ];
        assert!(ends.iter().all(|end| *end <= 1080.0), "{ends:?}");
    }
}
