//! The settings: what's on each page, and what the remote does there. How they look is in
//! `settings_view`. Like `browse`, it knows nothing of the TV.

use crate::browse::{moved, steps};
use crate::library::{Part, State, crowd};
use crate::times::{clock, day};
use platform::keys::Key;
use std::time::{Duration, Instant};
use store::Details;

/// How long without a key before it closes, and with the page for phones open, which takes typing.
const CLOSES: Duration = Duration::from_secs(5 * 60);
const PHONE_CLOSES: Duration = Duration::from_secs(30 * 60);
/// How many rows fit on the screen, and of the categories, which are smaller.
pub const ROWS: usize = 8;
pub const TICKS: usize = 12;
/// How many days of the guide can be kept.
const DAYS: [i64; 5] = [1, 2, 3, 5, 7];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    Playlists,
    /// One playlist, by its id.
    Playlist(i64),
    /// Which of its categories are shown.
    Categories(i64),
    /// The address to open on a phone.
    Phone,
}

/// What a row does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Open(Page),
    Days,
    Logos,
    WithTv,
    Nerds,
    /// Shows or hides one of a playlist's categories, or all of them.
    Show(i64, Option<usize>, bool),
    Refresh(i64),
    Remove(i64),
    Erase,
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub name: String,
    /// What it's set to.
    pub value: String,
    /// More about it, underneath.
    pub note: String,
    /// For something that can be ticked, whether it is.
    pub tick: Option<bool>,
    act: Act,
}

/// Something for the rest of the app to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    Days(i64),
    Logos(bool),
    WithTv(bool),
    Nerds(bool),
    /// Show or hide one of a playlist's categories, by its place in the facts, or all of them.
    Show(i64, Option<usize>, bool),
    Refresh(i64),
    Remove(i64),
    /// Remove everything that's been kept on the TV, and close the app.
    Erase,
    Closed,
}

/// One of a playlist's categories.
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    pub name: String,
    /// How many channels are in it.
    pub channels: usize,
    pub shown: bool,
}

/// What there is to show.
#[derive(Default)]
pub struct Facts {
    pub playlists: Vec<(Details, State)>,
    /// Those of the playlist whose page is open.
    pub categories: Vec<Category>,
    pub days: i64,
    pub logos: bool,
    pub with_tv: bool,
    pub nerds: bool,
    /// In seconds since 1970.
    pub time: i64,
}

/// Where someone is on a page: the highlighted row, and the first on screen.
struct Place {
    page: Page,
    at: usize,
    top: usize,
}

impl Place {
    fn new(page: Page) -> Place {
        Place { page, at: 0, top: 0 }
    }
}

pub struct Settings {
    /// The pages that are open, each from the one before.
    pages: Vec<Place>,
    /// Whether pressing OK again removes the playlist, or everything.
    sure: bool,
    touched: Instant,
    /// Since when Up or Down has been held.
    held: Instant,
}

fn row(name: &str, value: impl Into<String>, note: impl Into<String>, act: Act) -> Row {
    Row { name: name.into(), value: value.into(), note: note.into(), tick: None, act }
}

fn on_off(on: bool) -> &'static str {
    if on { "On" } else { "Off" }
}

fn count(number: usize, what: &str) -> String {
    format!("{} {what}{}", crowd(number), if number == 1 { "" } else { "s" })
}

/// "today at 14:05"
fn when(then: i64, now: i64) -> String {
    let day = match day(then, now) {
        "Today" => "today".into(),
        // Never "Tomorrow": it's in the past.
        _ if (now - then) > 6 * 24 * 60 * 60 => "over a week ago".into(),
        day => format!("on {day}"),
    };
    if day.ends_with("ago") { day } else { format!("{day} at {}", clock(then)) }
}

/// How a playlist is getting on, in a line or two.
fn about((playlist, state): &(Details, State), time: i64) -> Vec<String> {
    let channels = match (&state.doing, &state.channels, playlist.refreshed) {
        (Some(Part::Channels), ..) => "Reading its channels…".into(),
        (_, Some(why), _) => format!("Its channels couldn't be read: {why}"),
        (_, None, Some(then)) => format!("Channels read {}", when(then, time)),
        (_, None, None) => "Its channels haven't been read yet".into(),
    };
    let guide = match (&state.doing, &state.guide, playlist.guide) {
        (Some(Part::Guide), ..) => "Reading its guide…".into(),
        (_, Some(why), _) => format!("Its guide couldn't be read: {why}"),
        (_, None, Some(then)) => format!("Guide up to date {}", when(then, time)),
        (_, None, None) => "No guide yet".into(),
    };
    vec![channels, guide]
}

impl Settings {
    pub fn open(page: Page, now: Instant) -> Settings {
        Settings { pages: vec![Place::new(page)], sure: false, touched: now, held: now }
    }

    pub fn page(&self) -> Page {
        self.pages.last().map_or(Page::Main, |place| place.page)
    }

    pub fn at(&self) -> usize {
        self.pages.last().map_or(0, |place| place.at)
    }

    /// The first row on screen.
    pub fn top(&self) -> usize {
        self.pages.last().map_or(0, |place| place.top)
    }

    /// The playlist that the page is about.
    pub fn playlist(&self) -> Option<i64> {
        match self.page() {
            Page::Playlist(id) | Page::Categories(id) => Some(id),
            _ => None,
        }
    }

    /// How many rows fit on the screen.
    pub fn visible(&self) -> usize {
        if matches!(self.page(), Page::Categories(_)) { TICKS } else { ROWS }
    }

    pub fn title(&self, facts: &Facts) -> String {
        match self.page() {
            Page::Main => "Settings".into(),
            Page::Playlists => "Playlists".into(),
            Page::Phone => "Add from phone".into(),
            Page::Categories(_) => "Categories to show".into(),
            Page::Playlist(id) => {
                facts.playlists.iter().find(|(p, _)| p.id == id).map_or_else(String::new, |(p, _)| p.name.clone())
            }
        }
    }

    /// What's said about the page, above its rows.
    pub fn about(&self, facts: &Facts) -> Vec<String> {
        let id = match self.page() {
            Page::Playlist(id) => id,
            Page::Categories(_) => return vec!["Only those with a tick are in the guide, lists and favourites".into()],
            _ => return Vec::new(),
        };
        let Some(playlist) = facts.playlists.iter().find(|(p, _)| p.id == id) else { return Vec::new() };
        let mut lines = vec![count(playlist.0.channels, "channel")];
        lines.extend(about(playlist, facts.time));
        lines
    }

    pub fn rows(&self, facts: &Facts) -> Vec<Row> {
        let from_phone = "Scan a code with your phone, and type or send the playlist there";
        let add = row("Add from phone", "", from_phone, Act::Open(Page::Phone));
        match self.page() {
            Page::Main => {
                let names: Vec<&str> = facts.playlists.iter().map(|(p, _)| p.name.as_str()).collect();
                let days = count(facts.days as usize, "day");
                let (erase, note) = if self.sure {
                    (
                        "Press OK again to remove it all",
                        "The app closes, and starts from nothing the next time it's opened",
                    )
                } else {
                    ("Remove all data", "Playlists, logins, favourites and settings. Uninstalling leaves them behind")
                };
                vec![
                    row("Playlists", names.len().to_string(), names.join(", "), Act::Open(Page::Playlists)),
                    add,
                    row("Keep the guide for", days, "More days take longer to read and use more storage", Act::Days),
                    row(
                        "Channel logos",
                        on_off(facts.logos),
                        "Shows each channel's logo in the guide and the channel list",
                        Act::Logos,
                    ),
                    row(
                        "Start with the TV",
                        on_off(facts.with_tv),
                        "The TV comes on to Tellycine if it was the last thing you watched",
                        Act::WithTv,
                    ),
                    row(
                        "Stats for nerds",
                        on_off(facts.nerds),
                        "Shows how the picture, sound and connection are doing",
                        Act::Nerds,
                    ),
                    row(erase, "", note, Act::Erase),
                ]
            }
            Page::Playlists => {
                let one = |playlist: &(Details, State)| {
                    let (details, _) = playlist;
                    let note = about(playlist, facts.time).join("  ·  ");
                    row(&details.name, count(details.channels, "channel"), note, Act::Open(Page::Playlist(details.id)))
                };
                facts.playlists.iter().map(one).chain([add]).collect()
            }
            Page::Playlist(id) => {
                let refresh = "Reads its channels and guide again, which also happens by itself";
                let (remove, note) = if self.sure {
                    ("Press OK again to remove it", "Its channels, guide and favourites go from this TV")
                } else {
                    ("Remove", "To change its login, add it again from your phone with the same name")
                };
                let (shown, all) = (facts.categories.iter().filter(|c| c.shown).count(), facts.categories.len());
                let shown = if shown == all { "All".into() } else { format!("{} of {}", crowd(shown), crowd(all)) };
                let which = "Choose which of its categories are in the guide and lists";
                vec![
                    row("Categories to show", shown, which, Act::Open(Page::Categories(id))),
                    row("Refresh now", "", refresh, Act::Refresh(id)),
                    row(remove, "", note, Act::Remove(id)),
                ]
            }
            Page::Categories(id) => {
                let all = [("Show all", true), ("Hide all", false)];
                let all = all.map(|(name, on)| row(name, "", "", Act::Show(id, None, on)));
                let one = |(i, category): (usize, &Category)| Row {
                    tick: Some(category.shown),
                    ..row(category.name.trim(), crowd(category.channels), "", Act::Show(id, Some(i), !category.shown))
                };
                all.into_iter().chain(facts.categories.iter().enumerate().map(one)).collect()
            }
            Page::Phone => vec![row("Done", "", "", Act::Done)],
        }
    }

    fn back(&mut self) -> Option<Asked> {
        self.sure = false;
        if self.pages.len() < 2 {
            return Some(Asked::Closed);
        }
        self.pages.pop();
        None
    }

    fn go(&mut self, page: Page) {
        self.pages.push(Place::new(page));
    }

    pub fn key(&mut self, key: Key, repeat: bool, facts: &Facts, now: Instant) -> Option<Asked> {
        self.touched = now;
        let rows = self.rows(facts);
        let at = self.at().min(rows.len().saturating_sub(1));
        let act = rows.get(at).map(|row| row.act);
        let long = matches!(self.page(), Page::Categories(_));
        if !repeat {
            self.held = now;
        }
        match (key, act) {
            (Key::Up | Key::Down, _) => {
                self.sure = false;
                let by = if repeat && long { steps(now - self.held) } else { 1 };
                self.set_at(moved(at, by, key == Key::Down, repeat, rows.len()));
                None
            }
            (Key::ChannelUp | Key::ChannelDown, _) if long => {
                self.set_at(moved(at, TICKS - 1, key == Key::ChannelDown, true, rows.len()));
                None
            }
            _ if repeat => None,
            (Key::Back, _) => self.back(),
            (Key::Left | Key::Right, Some(Act::Days)) => {
                let days = DAYS.iter().position(|days| *days == facts.days).unwrap_or(2);
                let next = if key == Key::Right { days + 1 } else { days.wrapping_sub(1) };
                DAYS.get(next).map(|days| Asked::Days(*days))
            }
            (Key::Left | Key::Right, Some(Act::Logos)) => Some(Asked::Logos(!facts.logos)),
            (Key::Left | Key::Right, Some(Act::WithTv)) => Some(Asked::WithTv(!facts.with_tv)),
            (Key::Left | Key::Right, Some(Act::Nerds)) => Some(Asked::Nerds(!facts.nerds)),
            (Key::Left, _) => self.back(),
            (Key::Ok, Some(act)) | (Key::Right, Some(act @ Act::Open(_))) => self.act(act, facts),
            _ => None,
        }
    }

    fn act(&mut self, act: Act, facts: &Facts) -> Option<Asked> {
        match act {
            Act::Open(page) => {
                self.go(page);
                None
            }
            Act::Days => {
                let days = DAYS.iter().position(|days| *days == facts.days).unwrap_or(2);
                Some(Asked::Days(DAYS[(days + 1) % DAYS.len()]))
            }
            Act::Logos => Some(Asked::Logos(!facts.logos)),
            Act::WithTv => Some(Asked::WithTv(!facts.with_tv)),
            Act::Nerds => Some(Asked::Nerds(!facts.nerds)),
            Act::Show(id, which, on) => Some(Asked::Show(id, which, on)),
            Act::Refresh(id) => Some(Asked::Refresh(id)),
            Act::Remove(_) | Act::Erase if !self.sure => {
                self.sure = true;
                None
            }
            Act::Remove(id) => {
                self.back();
                Some(Asked::Remove(id))
            }
            Act::Erase => Some(Asked::Erase),
            Act::Done => self.back(),
        }
    }

    fn set_at(&mut self, at: usize) {
        let visible = self.visible();
        if let Some(place) = self.pages.last_mut() {
            place.at = at;
            place.top = place.top.clamp((at + 1).saturating_sub(visible), at);
        }
    }

    /// The pointer's on a row. False if there's nothing there.
    pub fn point(&mut self, row: usize, facts: &Facts, now: Instant) -> bool {
        let there = row < self.rows(facts).len();
        if there {
            self.touched = now;
            if row != self.at() {
                self.sure = false;
                self.set_at(row);
            }
        }
        there
    }

    /// Whatever's shown has changed, so its rows may have too.
    pub fn changed(&mut self, facts: &Facts) {
        let gone = |page: &Page| {
            matches!(page, Page::Playlist(id) | Page::Categories(id)
                if !facts.playlists.iter().any(|(p, _)| p.id == *id))
        };
        self.pages.retain(|place| !gone(&place.page));
        self.set_at(self.at().min(self.rows(facts).len().saturating_sub(1)));
    }

    /// When it closes by itself.
    pub fn closes(&self) -> Instant {
        self.touched + if self.page() == Page::Phone { PHONE_CLOSES } else { CLOSES }
    }

    /// Something's happened that shows it's still in use.
    pub fn touch(&mut self, now: Instant) {
        self.touched = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts {
        let one = |id, name: &str| {
            (Details { id, name: name.into(), channels: 1200, refreshed: Some(0), guide: None }, State::default())
        };
        let category = |i: usize| Category { name: format!("c{i}"), channels: 1000 + i, shown: i != 3 };
        let (playlists, categories) = (vec![one(1, "One"), one(4, "Two")], (0..40).map(category).collect());
        Facts { playlists, categories, days: 3, logos: true, with_tv: false, nerds: true, time: 60 }
    }

    struct Try {
        settings: Settings,
        facts: Facts,
        now: Instant,
    }

    impl Try {
        fn new(page: Page) -> Try {
            let now = Instant::now();
            Try { settings: Settings::open(page, now), facts: facts(), now }
        }

        fn keys(&mut self, keys: &[Key]) -> Option<Asked> {
            keys.iter().map(|key| self.settings.key(*key, false, &self.facts, self.now)).last().flatten()
        }

        fn on(&self) -> String {
            self.settings.rows(&self.facts)[self.settings.at()].name.clone()
        }
    }

    #[test]
    fn pages_open_from_each_other_and_back_closes_them() {
        let mut t = Try::new(Page::Main);
        assert_eq!(t.keys(&[Key::Ok, Key::Down, Key::Ok]), None);
        assert_eq!((t.settings.page(), t.settings.title(&t.facts)), (Page::Playlist(4), "Two".into()));
        assert_eq!(t.settings.about(&t.facts)[0], "1,200 channels");
        // Each is where it was left.
        assert_eq!(t.keys(&[Key::Back]), None);
        assert_eq!((t.settings.page(), t.on()), (Page::Playlists, "Two".into()));
        assert_eq!(t.keys(&[Key::Left]), None);
        assert_eq!(t.keys(&[Key::Back]), Some(Asked::Closed));
        // Opened for a phone, there's nothing behind it.
        assert_eq!(Try::new(Page::Phone).keys(&[Key::Ok]), Some(Asked::Closed));
    }

    #[test]
    fn settings_change_with_ok_or_sideways() {
        let mut t = Try::new(Page::Main);
        assert_eq!(t.keys(&[Key::Down, Key::Down, Key::Ok]), Some(Asked::Days(5)));
        assert_eq!(t.keys(&[Key::Left]), Some(Asked::Days(2)));
        t.facts.days = 7;
        assert_eq!((t.keys(&[Key::Right]), t.keys(&[Key::Ok])), (None, Some(Asked::Days(1))));
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), Some(Asked::Logos(false)));
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), Some(Asked::WithTv(true)));
        assert_eq!(t.keys(&[Key::Down, Key::Right]), Some(Asked::Nerds(false)));
        t.keys(&[Key::Down]);
        // Round to the top, but not with the key held.
        assert_eq!(t.settings.key(Key::Down, true, &t.facts, t.now), None);
        assert_eq!(t.on(), "Remove all data");
        t.keys(&[Key::Down]);
        assert_eq!(t.on(), "Playlists");
    }

    #[test]
    fn removing_a_playlist_takes_two_presses() {
        let mut t = Try::new(Page::Main);
        t.keys(&[Key::Ok, Key::Down, Key::Ok]);
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), Some(Asked::Refresh(4)));
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), None);
        assert_eq!(t.on(), "Press OK again to remove it");
        t.keys(&[Key::Up, Key::Down]);
        assert_eq!(t.on(), "Remove");
        assert_eq!(t.keys(&[Key::Ok, Key::Ok]), Some(Asked::Remove(4)));
        assert_eq!(t.settings.page(), Page::Playlists);
    }

    #[test]
    fn removing_everything_takes_two_presses() {
        let mut t = Try::new(Page::Main);
        assert_eq!(t.keys(&[Key::Up, Key::Ok]), None);
        assert_eq!(t.on(), "Press OK again to remove it all");
        // Anything else, and it's asked again.
        t.keys(&[Key::Up, Key::Down]);
        assert_eq!((t.on(), t.keys(&[Key::Right])), ("Remove all data".into(), None));
        assert_eq!(t.keys(&[Key::Ok]), None);
        assert_eq!(t.keys(&[Key::Ok]), Some(Asked::Erase));
    }

    #[test]
    fn categories_are_ticked_one_by_one_or_all_at_once() {
        let mut t = Try::new(Page::Main);
        t.keys(&[Key::Ok, Key::Down, Key::Ok]);
        assert_eq!(t.settings.rows(&t.facts)[0].value, "39 of 40");
        t.keys(&[Key::Ok]);
        assert_eq!((t.settings.page(), t.on()), (Page::Categories(4), "Show all".into()));
        assert_eq!(t.keys(&[Key::Ok]), Some(Asked::Show(4, None, true)));
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), Some(Asked::Show(4, None, false)));
        assert_eq!(t.keys(&[Key::Down, Key::Ok]), Some(Asked::Show(4, Some(0), false)));
        assert_eq!(t.keys(&[Key::Down, Key::Down, Key::Down, Key::Ok]), Some(Asked::Show(4, Some(3), true)));
        // There can be hundreds, so it goes by the page, and faster the longer it's held.
        t.keys(&[Key::ChannelDown]);
        assert_eq!((t.settings.at(), t.settings.top()), (5 + TICKS - 1, 5));
        t.keys(&[Key::Down]);
        t.now += Duration::from_secs(3);
        t.settings.key(Key::Down, true, &t.facts, t.now);
        assert_eq!(t.settings.at(), 5 + TICKS + 4);
        assert_eq!(t.keys(&[Key::Left]), None);
        assert_eq!((t.settings.page(), t.settings.at()), (Page::Playlist(4), 0));
        // It goes with its playlist too.
        t.keys(&[Key::Ok]);
        t.facts.playlists.pop();
        t.settings.changed(&t.facts);
        assert_eq!(t.settings.page(), Page::Playlists);
    }

    #[test]
    fn a_page_goes_with_its_playlist() {
        let mut t = Try::new(Page::Main);
        t.keys(&[Key::Ok, Key::Down, Key::Down]);
        assert_eq!(t.on(), "Add from phone");
        t.keys(&[Key::Up, Key::Ok]);
        t.facts.playlists.pop();
        t.settings.changed(&t.facts);
        assert_eq!((t.settings.page(), t.on()), (Page::Playlists, "Add from phone".into()));
    }

    #[test]
    fn a_long_list_only_scrolls_as_far_as_it_has_to() {
        let mut t = Try::new(Page::Playlists);
        let one = t.facts.playlists.remove(0);
        t.facts.playlists = (0..12).map(|_| one.clone()).collect();
        t.keys(&[Key::Down; 10]);
        assert_eq!((t.settings.at(), t.settings.top()), (10, 3));
        // The pointer's on something that's on screen already, so nothing moves under it.
        assert!(t.settings.point(4, &t.facts, t.now));
        assert_eq!((t.settings.at(), t.settings.top()), (4, 3));
        t.keys(&[Key::Up, Key::Up]);
        assert_eq!((t.settings.at(), t.settings.top()), (2, 2));
        assert!(!t.settings.point(13, &t.facts, t.now));
    }

    #[test]
    fn playlists_say_how_they_are() {
        let (mut details, mut state) = facts().playlists.remove(0);
        let say = |details: &Details, state: &State| about(&(details.clone(), state.clone()), 100 * 24 * 60 * 60);
        assert_eq!(say(&details, &state), ["Channels read over a week ago", "No guide yet"]);
        details.guide = Some(100 * 24 * 60 * 60 - 60);
        assert!(say(&details, &state)[1].starts_with("Guide up to date "));
        (state.doing, state.channels) = (Some(Part::Guide), Some("the server answered 502".into()));
        let expected = ["Its channels couldn't be read: the server answered 502", "Reading its guide…"];
        assert_eq!(say(&details, &state), expected);
    }
}
