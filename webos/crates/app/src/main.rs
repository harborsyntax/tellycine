//! Tellycine for LG webOS: live TV from your own playlists.

mod adding;
mod banner;
mod browse;
mod channels;
mod compare;
mod decoder;
mod guide;
mod languages;
mod lg;
mod library;
mod log;
mod logos;
mod look;
mod multi;
mod multi_view;
mod nerds;
mod phone_page;
mod settings;
mod settings_view;
mod times;
mod tour;
mod tuner;
mod views;
mod zap;

use banner::{Banner, Now, Screen};
use browse::{Browse, Did, View, World};
use channels::{Arranged, Channels, List, Mark, by_name};
use compare::Compare;
use decoder::{LOUDEST, Output};
use guide::Guide;
use library::{Library, Update};
use logos::Logos;
use multi::{Layout, Multi};
use multi_view::MultiShown;
use nerds::Nerds;
use phone_page::PhonePage;
use platform::keys::Key;
use platform::window::{Event, Window, key_name};
use platform::{device, startup};
use settings::{Asked, Facts, Page, Settings};
use settings_view::SettingsShown;
use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use tour::{Do, Tour};
use tuner::{Area, Change, Tuner, WHOLE};
use ui::{Canvas, Fonts};
use views::{MINI, Picture, Shown};
use zap::{Action, Zap};

const ID: &str = "app.tellycine.webos";
const SIZE: (i32, i32) = (1920, 1080);

/// SDL's numbers for the app having gone to the background, and having come back.
const IN_BACKGROUND: u32 = 260;
const IN_FRONT: u32 = 262;

/// How long to sleep between looks when nothing's happening, and while a channel's opening.
const IDLE: Duration = Duration::from_millis(250);
const BUSY: Duration = Duration::from_millis(10);
/// The same while there are logos to come, which can take a while.
const SOON: Duration = Duration::from_millis(60);
/// Playlists aren't refreshed until the first picture's up, or this long after opening.
const REFRESH: Duration = Duration::from_secs(8);
/// How often to see whether a playlist or guide is due, and how soon after one couldn't be read.
const LOOK: Duration = Duration::from_secs(30 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(5 * 60);
/// How many channels either side have what's on them ready.
const NEAR: usize = 3;
/// How long Back's held to go back to the picture. For how long after that the TV saying it's held is
/// about the same press, and for how long after the TV's said so already.
const HOLD: Duration = Duration::from_millis(500);
const SAME_HOLD: Duration = Duration::from_secs(5);
const SAID: Duration = Duration::from_secs(1);
/// A frame that took longer than this was seen to.
const LATE: Duration = Duration::from_millis(25);
/// The pointer's main button.
const LEFT_BUTTON: u8 = 1;

/// Names of what's remembered.
const LAST: &str = "last channel";
const PREVIOUS: &str = "previous channel";
const LIST: &str = "last list";
const SORTING: &str = "sorting";
const NERDS: &str = "stats for nerds";
const WITH_TV: &str = "start with the TV";
const LOGOS: &str = "logos";
const LAYOUT: &str = "multi-view layout";
const ON: &str = "on";
const OFF: &str = "off";

fn main() -> ExitCode {
    let started = Instant::now();
    let path = log::start(started);
    log!("Tellycine {} for webOS", env!("CARGO_PKG_VERSION"));
    if let Some(path) = path {
        log!("log: {}", path.display());
    }
    match run(started) {
        Ok(()) => {
            log!("closed");
            ExitCode::SUCCESS
        }
        Err(e) => {
            log!("FAILED {e}");
            ExitCode::FAILURE
        }
    }
}

fn describe(window: &Window) {
    use platform::gl;
    let (width, height) = window.size();
    log!("window: {width}x{height}, {} transparency bits, video driver {}", window.alpha_bits(), window.driver());
    let (panel, rate) = window.panel();
    log!("panel: {panel:?}, refresh rate {rate:?}, swap interval {}", window.swap_interval());
    log!("graphics: {}, {}, {}", window.gl.text(gl::VENDOR), window.gl.text(gl::RENDERER), window.gl.text(gl::VERSION));
    device::report().iter().for_each(|line| log!("{line}"));
}

fn run(started: Instant) -> Result<(), String> {
    // The TV passes what the app was launched with as JSON.
    let asked = |what: &str| std::env::args().skip(1).any(|a| a.contains(&format!("\"{what}\"")));
    let mut library = Library::open(asked("public"))?;
    let lineup = library.store.lineup().map_err(|e| format!("the channels couldn't be read: {e}"))?;
    log!("{} channels in {} playlists", lineup.channels.len(), lineup.playlists.len());
    let favourites = library.store.favourites().map_err(|e| format!("the favourites couldn't be read: {e}"))?;
    let favourites = favourites.into_iter().map(|(playlist, id, name)| Mark { playlist, id, name });
    let sounds = library.store.sounds().map_err(|e| format!("the sound tracks couldn't be read: {e}"))?;
    let mut channels = Channels::new(lineup, favourites.collect());
    let window = Window::open("Tellycine", SIZE.0, SIZE.1)?;
    log!("window open");
    let tuner = Tuner::new(&window, ID, Output::Alone);
    let canvas = Canvas::new(&window.gl, Fonts::load()?)?;
    let tour = if asked("guide tour") {
        Some(Tour::guide(started))
    } else {
        (asked("tour") || asked("public")).then(|| Tour::new(started))
    };
    let setting = |name: &str| library.store.setting(name).ok().flatten();
    channels.arrange(Arranged::read(&setting(SORTING).unwrap_or_default()));
    let mut app = App {
        window,
        canvas,
        tuner,
        second: None,
        closing: Vec::new(),
        multi: None,
        layout: Layout::read(&setting(LAYOUT).unwrap_or_default()),
        picking: None,
        zap: Zap::new(channels, started),
        browse: Browse::new(started),
        guide: Guide::open(&library.file),
        logos: Logos::open(&library.file.with_file_name("logos.db"), setting(LOGOS).as_deref() != Some(OFF)),
        settings: None,
        facts: Facts { with_tv: setting(WITH_TV).as_deref() == Some(ON), ..Facts::default() },
        phone: None,
        asking: None,
        hiding: false,
        back: None,
        same: None,
        sounds: sounds.into_iter().map(|(playlist, id, sound)| ((playlist, id), sound)).collect(),
        nerds: (setting(NERDS).as_deref() == Some(ON)).then(Nerds::default),
        days: library.days,
        frames: Frames::default(),
        away: false,
        refreshed: None,
        tour,
        compare: asked("compare").then(|| Compare::new(started)),
        pressed: None,
    };
    let read = |name: &str| setting(name).and_then(|text| Mark::read(&text));
    app.zap.set_previous(read(PREVIOUS));
    app.zap.set_list(app.zap.channels.read(&setting(LIST).unwrap_or_default()));
    let action = app.zap.begin(read(LAST).as_ref(), started);
    app.act(action, &library);
    if !library.has_playlists() {
        app.open_settings(Page::Phone, &library);
    }
    let result = app.watch(&mut library, started);
    let App { window, mut tuner, second, closing, .. } = app;
    // Both at once, and then each is waited for.
    tuner.stop();
    closing.into_iter().chain(second).chain([tuner]).for_each(|tuner| tuner.finish(&window));
    result
}

/// How smoothly things have been moving.
#[derive(Default)]
struct Frames {
    /// When the last one was drawn, if something was moving then.
    last: Option<Instant>,
    since: Option<Instant>,
    count: u32,
    late: u32,
    slowest: Duration,
    /// How long the processor had spent on this thread before the first.
    worked: Duration,
}

impl Frames {
    /// How long it's been since the last frame, in seconds. It's no more than a few frames' worth, so
    /// what moves carries on from where it was.
    fn next(&mut self, now: Instant) -> f32 {
        let gap = self.last.map(|last| now - last);
        self.last = Some(now);
        if self.since.is_none() {
            (self.since, self.worked) = (Some(now), device::worked());
        }
        if let Some(gap) = gap {
            self.count += 1;
            self.late += u32::from(gap > LATE);
            self.slowest = self.slowest.max(gap);
        }
        gap.unwrap_or(Duration::from_millis(16)).as_secs_f32().min(0.05)
    }

    /// It's all still. Says how it went, if it went on for long enough to tell.
    fn stop(&mut self) {
        if let Some(since) = self.since.filter(|_| self.count >= 60) {
            log!(
                "moved for {} frames, {:.1} a second, {} late, slowest {:.1} ms, {:.1} ms of work each",
                self.count,
                f64::from(self.count) / since.elapsed().as_secs_f64(),
                self.late,
                self.slowest.as_secs_f64() * 1000.0,
                (device::worked() - self.worked).as_secs_f64() * 1000.0 / f64::from(self.count)
            );
        }
        *self = Frames::default();
    }
}

/// What a channel's being picked for in the guide.
#[derive(Clone, Copy, PartialEq)]
enum Picking {
    /// To go beside what's playing.
    Beside,
    /// To go in the place of one in multi-view.
    Instead(usize),
}

/// Part of the layout, as part of the window.
fn part([x, y, w, h]: [f32; 4]) -> Area {
    let (across, down) = (SIZE.0 as f32, SIZE.1 as f32);
    [x / across, y / down, w / across, h / down]
}

struct App {
    window: Window,
    canvas: Canvas,
    tuner: Tuner,
    /// For multi-view's other channel, once there's been one, and those that are done with.
    second: Option<Tuner>,
    closing: Vec<Tuner>,
    multi: Option<Multi>,
    /// The layout it had last.
    layout: Layout,
    picking: Option<Picking>,
    zap: Zap,
    browse: Browse,
    guide: Guide,
    logos: Logos,
    /// The settings, over whatever else is open, and what they show.
    settings: Option<Settings>,
    facts: Facts,
    /// The page for phones, while its address is on screen.
    phone: Option<PhonePage>,
    /// The TV's been asked to start with the app, or not to.
    asking: Option<(bool, Receiver<Result<(), String>>)>,
    /// Categories have been hidden or shown since the channels were last read.
    hiding: bool,
    /// Since when Back's been held, if that's still to do something, and until when it's the same press
    /// once it has.
    back: Option<Instant>,
    same: Option<Instant>,
    /// The sound tracks that have been chosen, by the channel's playlist and id.
    sounds: HashMap<(i64, String), String>,
    /// There while they're showing.
    nerds: Option<Nerds>,
    /// How many days of the guide there are.
    days: i64,
    frames: Frames,
    /// In the background.
    away: bool,
    /// When playlists were last looked at.
    refreshed: Option<Instant>,
    tour: Option<Tour>,
    compare: Option<Compare>,
    /// When a key was pressed that hasn't shown on screen yet.
    pressed: Option<Instant>,
}

impl App {
    /// False once it's time to leave.
    fn act(&mut self, action: Option<Action>, library: &Library) -> bool {
        match action {
            None => {}
            Some(Action::Leave) => return false,
            Some(Action::Browse(view)) => {
                let list = self.zap.list();
                self.browsing(|browse, w| browse.open(view, list, w));
            }
            Some(Action::Jump(at)) => self.browsing(|browse, w| browse.jump(at, w)),
            Some(Action::Open) => {
                let Some(channel) = self.zap.current() else { return true };
                log!("channel {}: {}", self.zap.number().unwrap_or(0), channel.name);
                self.remember_channel(library);
                self.tune();
            }
        }
        true
    }

    fn remember_channel(&self, library: &Library) {
        let Some(channel) = self.zap.current() else { return };
        library.remember(LAST, Mark::of(channel).write());
        library.remember(LIST, self.zap.channels.write(self.zap.list()));
        if let Some(previous) = self.zap.previous() {
            library.remember(PREVIOUS, previous.write());
        }
    }

    /// Opens the current channel, with the sound track that's been chosen for it.
    fn tune(&mut self) {
        let Some(channel) = self.zap.current() else { return };
        let chosen = self.sounds.get(&(channel.playlist, channel.id.clone())).cloned();
        self.tuner.open(&channel.source, chosen);
    }

    // Multi-view.

    fn second(&mut self) -> &mut Tuner {
        self.second.get_or_insert_with(|| Tuner::new(&self.window, ID, Output::Sub))
    }

    fn tuner_on(&self, output: Output) -> Option<&Tuner> {
        if output == Output::Sub { self.second.as_ref() } else { Some(&self.tuner) }
    }

    /// Opens the channel that multi-view has on one of the TV's outputs, once whatever was on either has
    /// let go of the TV's decoders.
    fn tune_in(&mut self, output: Output) {
        let Some(tile) = self.multi.iter().flat_map(|multi| &multi.tiles).find(|tile| tile.output == output) else {
            return;
        };
        let channel = &tile.channel;
        log!("multi-view, {output:?}: {}", channel.name);
        let chosen = self.sounds.get(&(channel.playlist, channel.id.clone())).cloned();
        let source = channel.source.clone();
        self.hear();
        let others = if output == Output::Sub {
            self.tuner.closing().to_vec()
        } else {
            self.second.iter().flat_map(Tuner::closing).cloned().collect()
        };
        let tuner = if output == Output::Sub { self.second() } else { &mut self.tuner };
        tuner.set_output(output);
        tuner.wait_for(&others);
        tuner.open(&source, chosen);
    }

    /// Has each channel be as loud as it's meant to be.
    fn hear(&mut self) {
        let volumes: Vec<_> = self.multi.iter().flat_map(Multi::volumes).collect();
        for (output, volume) in volumes {
            let tuner = if output == Output::Sub { self.second() } else { &mut self.tuner };
            tuner.set_volume(volume);
        }
    }

    /// Opens the guide to pick a channel for multi-view.
    fn start_picking(&mut self, picking: Picking) {
        self.picking = Some(picking);
        if self.browse.view != Some(View::Guide) {
            let list = self.zap.list();
            self.browsing(|browse, w| browse.open(View::Guide, list, w));
        }
    }

    /// A channel's been picked for multi-view, which starts it if it isn't on yet.
    fn pick(&mut self, at: usize) {
        let now = Instant::now();
        let (Some(picked), Some(current)) = (self.zap.channels.get(at).cloned(), self.zap.current().cloned()) else {
            return;
        };
        let instead = match self.picking {
            Some(Picking::Instead(which)) => Some(which),
            _ => None,
        };
        let playing = match &self.multi {
            Some(multi) => {
                let others = multi.tiles.iter().enumerate().filter(|(i, _)| Some(*i) != instead);
                others.map(|(_, tile)| &tile.channel).collect()
            }
            None => vec![&current],
        };
        if let Some(why) = multi::refusal(&playing, &picked, self.zap.channels.connections(picked.playlist)) {
            return self.zap.say(why, now);
        }
        let starting = self.multi.is_none();
        let multi = self.multi.get_or_insert_with(|| Multi::new(current, self.layout, now));
        let output = match instead {
            Some(which) => multi.change(which, picked, now),
            None => Some(multi.add(picked, now)),
        };
        self.browsing(|browse, _| browse.close());
        if starting {
            // Opened again, as the TV sets nearly everything aside for one that's on its own.
            self.tune_in(Output::Main);
        }
        if let Some(output) = output {
            self.tune_in(output);
        }
    }

    fn multi_key(&mut self, key: Key, repeat: bool, library: &Library) {
        let stopped = self.stopped();
        let Some(multi) = &mut self.multi else { return };
        let did = multi.key(key, repeat, stopped, Instant::now());
        self.hear();
        match did {
            None => {}
            Some(multi::Did::Add) => self.start_picking(Picking::Beside),
            Some(multi::Did::Change(which)) => self.start_picking(Picking::Instead(which)),
            Some(multi::Did::Again(which)) => {
                if let Some(output) = self.multi.as_ref().and_then(|multi| multi.tiles.get(which)).map(|t| t.output) {
                    self.tune_in(output);
                }
            }
            Some(multi::Did::Remove(which)) => match self.multi.as_mut().and_then(|multi| multi.remove(which)) {
                Some(Output::Sub) => self.second().stop(),
                Some(_) => self.tuner.stop(),
                None => {}
            },
            Some(multi::Did::Leave(which)) => self.leave_multi(which, library),
            Some(multi::Did::Layout) => {
                self.layout = self.multi.as_ref().map(|multi| multi.layout).unwrap_or_default();
                library.remember(LAYOUT, self.layout.write().into());
            }
        }
        self.hear();
    }

    /// Whether the highlighted channel in multi-view has given up playing.
    fn stopped(&self) -> bool {
        let tile = self.multi.as_ref().and_then(|multi| multi.tiles.get(multi.at));
        tile.and_then(|tile| self.tuner_on(tile.output)).is_some_and(Tuner::given_up)
    }

    /// Goes on with just one of the channels.
    fn leave_multi(&mut self, which: usize, library: &Library) {
        let now = Instant::now();
        let Some(mut multi) = self.multi.take() else { return };
        self.picking = None;
        let tile = multi.tiles.swap_remove(which.min(multi.tiles.len() - 1));
        log!("leaving multi-view for {}", tile.channel.name);
        if let Some(mut second) = self.second.take() {
            second.stop();
            self.tuner.wait_for(second.closing());
            self.closing.push(second);
        }
        let goes_on = tile.output == Output::Main && self.tuner.goes_on();
        self.tuner.set_output(Output::Alone);
        self.tuner.set_volume(LOUDEST);
        let at = self.zap.channels.find(&Mark::of(&tile.channel));
        if let Some(at) = at {
            self.zap.watch(at, self.zap.list(), now);
            self.remember_channel(library);
        }
        if goes_on && at.is_some() {
            self.zap.picture(now);
        } else {
            self.tune();
        }
    }

    /// The pictures there are, and which part of the layout each is in.
    fn pictures(&self) -> Vec<(Output, [f32; 4])> {
        let guide = self.browse.view == Some(View::Guide);
        match &self.multi {
            None if guide => vec![(Output::Alone, MINI)],
            None => vec![(Output::Alone, multi::SCREEN)],
            Some(multi) => {
                // All of them fit in the guide's corner.
                let small = || Layout::Grid.cells(multi.tiles.len(), MINI, 0.0);
                let cells = if guide { small() } else { multi.cells() };
                multi.tiles.iter().map(|tile| tile.output).zip(cells).collect()
            }
        }
    }

    /// Puts the pictures where they go: those that get bigger, or the rest.
    fn place(&mut self, bigger: bool) {
        for (output, area) in self.pictures() {
            let area = if area == multi::SCREEN { WHOLE } else { part(area) };
            let tuner = if output == Output::Sub { self.second.as_mut() } else { Some(&mut self.tuner) };
            if let Some(tuner) = tuner.filter(|tuner| (area[2] > tuner.area()[2]) == bigger) {
                tuner.set_area(&self.window, area);
            }
        }
    }

    /// What there is to know for the channel list and guide.
    fn world(&self, now: Instant) -> World<'_> {
        let (sounds, sound) = self.tuner.sounds();
        // The one that's being replaced, or the first.
        let tile = self.multi.as_ref().and_then(|multi| match self.picking {
            Some(Picking::Instead(which)) => multi.tiles.get(which),
            _ => multi.tiles.first(),
        });
        let watching = match tile {
            Some(tile) => self.zap.channels.find(&Mark::of(&tile.channel)),
            None => self.zap.at(),
        };
        World {
            channels: &self.zap.channels,
            guide: &self.guide,
            logos: &self.logos,
            time: device::now(),
            now,
            watching,
            sounds,
            sound,
            nerds: self.nerds.is_some(),
            days: self.days,
            picking: self.picking.is_some(),
        }
    }

    /// Has the channel list or guide do something.
    fn browsing<R>(&mut self, what: impl FnOnce(&mut Browse, World) -> R) -> R {
        let was_open = self.browse.is_open();
        let mut browse = std::mem::replace(&mut self.browse, Browse::new(Instant::now()));
        let done = what(&mut browse, self.world(Instant::now()));
        self.browse = browse;
        self.zap.browsing = self.browse.is_open();
        if was_open && !self.browse.is_open() {
            self.picking = None;
            self.multi.iter_mut().for_each(|multi| multi.touch(Instant::now()));
        }
        done
    }

    /// Does what was decided in the channel list or guide. False once it's time to leave.
    fn did(&mut self, did: Option<Did>, library: &Library) -> bool {
        let now = Instant::now();
        match did {
            None => true,
            Some(Did::Closed(list)) => {
                self.keep(list, library);
                true
            }
            Some(Did::Back) if self.picking.is_some() => {
                self.browsing(|browse, _| browse.close());
                true
            }
            Some(Did::Back) => {
                let action = self.zap.leave(false, now);
                self.act(action, library)
            }
            Some(Did::Multi(at)) => {
                // With the channel that's on, it's the other one that's still to be picked.
                if self.zap.at() == Some(at) {
                    self.start_picking(Picking::Beside)
                } else {
                    self.pick(at)
                }
                true
            }
            Some(Did::Watch(at, _)) if self.picking.is_some() => {
                self.pick(at);
                true
            }
            Some(Did::Watch(at, list)) => {
                let action = self.zap.watch(at, list, now);
                library.remember(LIST, self.zap.channels.write(list));
                self.act(action, library)
            }
            Some(Did::Favourite(at, on)) => {
                let Some(channel) = self.zap.channels.get(at).map(Mark::of) else { return true };
                library.set_favourite(channel, on);
                self.rearrange(|zap| zap.set_favourite(at, on));
                self.zap.say(if on { "Added to favourites" } else { "Removed from favourites" }, now);
                true
            }
            Some(Did::Sound(which)) => {
                let name = self.tuner.sounds().0.get(which).cloned();
                if let (Some(name), Some(sound), Some(channel)) =
                    (name, self.tuner.choose_sound(which), self.zap.current().map(Mark::of))
                {
                    self.zap.say(&format!("Sound: {name}"), now);
                    self.sounds.insert((channel.playlist, channel.id.clone()), sound.clone());
                    library.set_sound(channel, sound);
                }
                true
            }
            Some(Did::Nerds) => {
                self.show_nerds(self.nerds.is_none(), library);
                true
            }
            Some(Did::Arrange(arranged)) => {
                library.remember(SORTING, arranged.write());
                self.rearrange(|zap| zap.arrange(arranged));
                true
            }
            Some(Did::Settings) => {
                self.open_settings(Page::Main, library);
                true
            }
        }
    }

    /// Goes on with the list that was open in the guide, if the channel that's playing is in it.
    fn keep(&mut self, list: Option<List>, library: &Library) {
        let (Some(list), Some(at)) = (list, self.zap.at()) else { return };
        if list != self.zap.list() && self.zap.channels.contains(list, at) {
            self.zap.set_list(list);
            library.remember(LIST, self.zap.channels.write(list));
        }
    }

    /// Changes what's in the lists, or in what order, keeping what's highlighted.
    fn rearrange(&mut self, how: impl FnOnce(&mut Zap)) {
        let kept = self.browse.before(&self.zap.channels);
        how(&mut self.zap);
        self.browsing(|browse, w| browse.after(kept, w));
    }

    fn show_nerds(&mut self, on: bool, library: &Library) {
        self.nerds = on.then(Nerds::default);
        library.remember(NERDS, if on { ON } else { OFF }.into());
    }

    // The settings.

    fn open_settings(&mut self, page: Page, library: &Library) {
        self.settings = Some(Settings::open(page, Instant::now()));
        self.settings_changed(library);
    }

    fn close_settings(&mut self, library: &mut Library) {
        self.settings = None;
        self.phone = None;
        if self.days != library.days {
            self.days = library.days;
            library.refresh_guides();
        }
    }

    /// Something that the settings show may have changed.
    fn settings_changed(&mut self, library: &Library) {
        let Some(settings) = &mut self.settings else { return };
        let mut categories = settings.playlist().map(|id| library.categories(id)).unwrap_or_default();
        if self.zap.channels.arranged().categories_by_name {
            categories.sort_by_cached_key(|category| by_name(&category.name));
        }
        self.facts = Facts {
            playlists: library.details(),
            categories,
            days: library.days,
            nerds: self.nerds.is_some(),
            time: device::now(),
            logos: self.logos.on,
            with_tv: self.facts.with_tv,
        };
        settings.changed(&self.facts);
    }

    fn settings_key(&mut self, key: Key, repeat: bool, library: &mut Library) {
        let now = Instant::now();
        let Some(settings) = &mut self.settings else { return };
        let about = settings.playlist();
        let asked = settings.key(key, repeat, &self.facts, now);
        if settings.playlist() != about {
            self.settings_changed(library);
        }
        let Some(asked) = asked else { return };
        match asked {
            Asked::Closed => return self.close_settings(library),
            Asked::Days(days) => library.set_days(days),
            Asked::Logos(on) => {
                self.logos.on = on;
                library.remember(LOGOS, if on { ON } else { OFF }.into());
            }
            Asked::WithTv(on) => self.asking = Some((on, startup::set(ID, "Tellycine", on))),
            Asked::Nerds(on) => self.show_nerds(on, library),
            Asked::Show(playlist, which, on) => {
                let chosen = |i: usize| which.is_none_or(|which| which == i);
                let categories = self.facts.categories.iter_mut().enumerate();
                let changed = categories.filter(|(i, category)| chosen(*i) && category.shown != on);
                let names = changed.map(|(_, category)| {
                    category.shown = on;
                    category.name.clone()
                });
                library.set_hidden(playlist, names.collect(), !on);
                self.hiding = true;
                return;
            }
            Asked::Refresh(playlist) => library.refresh_now(playlist),
            Asked::Remove(playlist) => library.remove(playlist),
        }
        self.settings_changed(library);
    }

    /// Does what's due by now in the settings.
    fn tend_settings(&mut self, library: &mut Library, now: Instant) {
        if let Some((on, answer)) = &self.asking
            && let Ok(answer) = answer.try_recv()
        {
            log!("starting with the TV {}: {answer:?}", if *on { "on" } else { "off" });
            match answer {
                Ok(()) => {
                    self.facts.with_tv = *on;
                    library.remember(WITH_TV, if *on { ON } else { OFF }.into());
                }
                Err(_) => self.zap.say("The TV didn't allow that", now),
            }
            self.asking = None;
        }
        let choosing = self.settings.as_ref().is_some_and(|settings| matches!(settings.page(), Page::Categories(_)));
        if self.hiding && !choosing {
            self.hiding = false;
            library.tell();
        }
        let Some(settings) = &self.settings else { return };
        if now >= settings.closes() {
            return self.close_settings(library);
        }
        self.browse.touch(now);
        match &mut self.phone {
            _ if settings.page() != Page::Phone => self.phone = None,
            Some(phone) => phone.update(library, now),
            None => self.phone = Some(PhonePage::open(library, now)),
        }
    }

    /// A key's been pressed on the remote. False once it's time to leave.
    fn key_down(&mut self, key: Key, repeat: bool, library: &mut Library) -> bool {
        let now = Instant::now();
        match key {
            // It counts when it's let go, as holding it does something else.
            Key::Back => {
                if !repeat {
                    (self.back, self.same) = (Some(now), None);
                }
                true
            }
            // What the TV makes of a held Back, which might be after it's been held for long enough here.
            Key::Exit => {
                let same = self.same.is_some_and(|until| now < until);
                log!("the TV says Back is held{}", if same { ", which it was already" } else { "" });
                self.same = self.same.max(Some(now + SAID));
                repeat || same || self.back_held(library)
            }
            _ => self.key(key, repeat, library),
        }
    }

    /// Back's been held: closes whatever's over the picture, or leaves if there's nothing and it's held
    /// again. False once it's time to leave.
    fn back_held(&mut self, library: &mut Library) -> bool {
        self.back = None;
        self.browse.let_go();
        let open = self.browse.is_open() || self.settings.is_some() || self.zap.typed().is_some();
        self.zap.stop_typing();
        self.close_settings(library);
        let list = self.browse.view.map(|_| self.browse.list);
        self.browsing(|browse, _| browse.close());
        self.keep(list, library);
        if open {
            return true;
        }
        if self.multi.is_some() {
            // The first closes a channel's options, if they're open.
            self.multi_key(Key::Back, false, library);
            return true;
        }
        let action = self.zap.leave(true, Instant::now());
        self.act(action, library)
    }

    /// Something's been pressed. False once it's time to leave.
    fn key(&mut self, key: Key, repeat: bool, library: &mut Library) -> bool {
        let now = Instant::now();
        if self.settings.is_some() {
            self.settings_key(key, repeat, library);
            return true;
        }
        if key == Key::Ok && self.zap.current().is_none() {
            if !repeat {
                self.open_settings(if library.has_playlists() { Page::Main } else { Page::Phone }, library);
            }
            return true;
        }
        if self.multi.is_some() && !self.browse.is_open() {
            self.multi_key(key, repeat, library);
            return true;
        }
        let number = matches!(key, Key::Digit(_));
        if number && self.browse.view.is_none() {
            self.browsing(|browse, _| browse.close());
        }
        if self.browse.is_open() && !self.zap.typing(key) {
            let did = self.browsing(|browse, w| browse.key(key, repeat, w));
            return self.did(did, library);
        }
        // OK counts when it's let go, as holding it does something else.
        if key == Key::Ok && !self.zap.typing(key) {
            if !repeat {
                self.browse.press(now);
            }
            return true;
        }
        self.browse.let_go();
        let action = self.zap.key(key, repeat, now);
        self.act(action, library)
    }

    fn key_up(&mut self, key: Key, library: &mut Library) -> bool {
        if key == Key::Back {
            return self.back.take().is_none() || self.key(Key::Back, false, library);
        }
        if self.settings.is_some() {
            return true;
        }
        if self.browse.is_open() {
            let did = self.browsing(|browse, w| browse.release(key, w));
            return self.did(did, library);
        }
        if key != Key::Ok || !self.browse.let_go() {
            return true;
        }
        let action = self.zap.key(Key::Ok, false, Instant::now());
        self.act(action, library)
    }

    /// Where the pointer is in the layout, and what a click there amounts to.
    fn point(&mut self, x: i32, y: i32) -> Option<Key> {
        let (width, height) = self.window.size();
        let (x, y) = (x as f32 * SIZE.0 as f32 / width as f32, y as f32 * SIZE.1 as f32 / height as f32);
        if let Some(settings) = &mut self.settings {
            return settings_view::point(settings, x, y, &self.facts, Instant::now());
        }
        if !self.browse.is_open() {
            let stopped = self.stopped();
            return multi_view::point(self.multi.as_mut()?, x, y, stopped, Instant::now());
        }
        self.browsing(|browse, w| views::point(browse, x, y, w))
    }

    fn screen(&self, library: &Library, now: Instant) -> Screen {
        let phone = self.phone.as_ref().map(|phone| phone.shown.clone());
        let settings = self.settings.as_ref().map(|settings| SettingsShown::of(settings, &self.facts, phone));
        let message = self.zap.message().map(str::to_owned);
        if self.zap.current().is_none() {
            let notice = match library.trouble() {
                _ if !library.has_playlists() => {
                    ("No channels yet", "Press OK to add a playlist from your phone.".into())
                }
                _ if self.zap.channels.all_hidden() => {
                    let how = "Press OK for the settings, then choose a playlist and its categories to show.";
                    ("Every category is hidden", how.into())
                }
                Some(why) => ("Your channels couldn't be read", why.to_owned()),
                None => ("Getting your channels…", "This takes a moment the first time.".into()),
            };
            let notice = settings.is_none().then(|| (notice.0.into(), notice.1));
            return Screen { notice, settings, message, ..Screen::default() };
        }
        let world = self.world(now);
        let time = world.time;
        let trouble = |output| self.tuner_on(output).and_then(|tuner| tuner.trouble(now));
        let pictures = self.pictures().into_iter().map(|(on, area)| Picture { area, trouble: trouble(on) }).collect();
        let name = |tile: &multi::Tile| tile.channel.name.clone();
        let hint = self.picking.and_then(|picking| match (picking, &self.multi) {
            (Picking::Instead(which), Some(multi)) => {
                Some(format!("OK shows it instead of {}", name(multi.tiles.get(which)?)))
            }
            (_, Some(multi)) => Some(format!("OK shows it with {}", name(multi.tiles.first()?))),
            (_, None) => Some(format!("OK shows it with {}", self.zap.current()?.name)),
        });
        let browse = Shown::of(&self.browse, world, pictures, hint);
        let typed = self.zap.typed().map(|(typed, name)| (typed.to_owned(), name.map(str::to_owned)));
        if let Some(multi) = &self.multi {
            let given_up = |output| self.tuner_on(output).is_some_and(Tuner::given_up);
            let troubles: Vec<_> = multi.tiles.iter().map(|t| (trouble(t.output), given_up(t.output))).collect();
            let multi = (!self.browse.is_open()).then(|| MultiShown::of(multi, &troubles, now));
            return Screen { browse, multi, typed, message, ..Screen::default() };
        }
        let trouble = trouble(Output::Alone);
        let open = self.browse.is_open() || settings.is_some();
        let opacity = if open { 0.0 } else { self.zap.opacity(now) };
        let banner = self.zap.current().filter(|_| opacity > 0.0).map(|channel| {
            let channels = &self.zap.channels;
            let places: Vec<&str> =
                [channels.category(channel), channels.playlist(channel.playlist)].into_iter().flatten().collect();
            let (on, next) = self.guide.now(channel, time);
            Banner {
                number: self.zap.number(),
                name: channel.name.clone(),
                category: places.join("  ·  "),
                badges: self.tuner.badges(),
                now: on.map(|on| Now {
                    title: views::title(on).to_owned(),
                    times: times::span(on.start, on.stop),
                    progress: views::progress(on, time),
                }),
                next: next.map(|next| (times::clock(next.start), views::title(next).to_owned())),
                trouble,
                previous: self.zap.previous().map(|p| p.name.clone()),
                clock: times::clock(time),
                opacity,
            }
        });
        Screen {
            browse,
            multi: None,
            banner,
            typed,
            message,
            notice: None,
            settings,
            nerds: self.nerds.as_ref().filter(|_| !open).map(|nerds| nerds.lines.clone()).unwrap_or_default(),
        }
    }

    fn draw(&mut self, screen: &Screen) {
        // They're under whatever's on the screen until this is drawn, and the rest are after.
        self.place(true);
        // A second time only if it needed more letters than there was room for.
        for _ in 0..2 {
            self.canvas.start(self.window.size());
            screen.draw(&mut self.canvas);
            if !self.canvas.finish(&self.window.gl) {
                break;
            }
        }
        self.window.swap();
        self.place(false);
        if let Some(pressed) = self.pressed.take() {
            log!("  on screen {:.1} ms after the key", pressed.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Has the programmes read that are on screen, or might be soon.
    fn want(&mut self) {
        if let Some(known) = self.guide.take_known() {
            if self.zap.channels.arranged().with_guide {
                self.rearrange(|zap| zap.set_known(known));
            } else {
                self.zap.set_known(known);
            }
        }
        let channels = &self.zap.channels;
        let shown = if self.browse.view.is_some() { self.browse.wants() } else { Vec::new() };
        let shown = shown.into_iter().filter_map(|at| channels.get(at));
        self.logos.want(shown.clone().filter_map(|channel| channel.logo.as_ref()));
        self.guide.want(shown.chain(self.zap.current()).chain(self.zap.neighbours(NEAR)));
    }

    /// Channels in multi-view may have new addresses.
    fn renew_multi(&mut self) {
        for tile in self.multi.iter_mut().flat_map(|multi| &mut multi.tiles) {
            let channels = &self.zap.channels;
            let Some(channel) = channels.find(&Mark::of(&tile.channel)).and_then(|at| channels.get(at)) else {
                continue;
            };
            tile.channel = channel.clone();
            let tuner = if tile.output == Output::Sub { self.second.as_mut() } else { Some(&mut self.tuner) };
            if let Some(tuner) = tuner {
                tuner.renew(&channel.source);
            }
        }
    }

    /// Looks for playlists and guides that are due, once it won't slow the first channel down.
    fn refresh(&mut self, library: &mut Library, started: Instant, now: Instant) {
        let mut changed = false;
        while let Some(update) = library.update() {
            changed = true;
            match update {
                Update::Channels(lineup) => {
                    self.rearrange(|zap| zap.set_lineup(lineup));
                    if self.zap.is_orphan() {
                        self.zap.forget();
                        self.tuner.stop();
                    }
                    self.renew_multi();
                    match self.zap.current() {
                        Some(_) if self.multi.is_some() => {}
                        Some(channel) => self.tuner.renew(&channel.source),
                        None => {
                            let action = self.zap.begin(None, now);
                            self.act(action, library);
                        }
                    }
                }
                Update::Guide => self.guide.renew(),
                Update::Added(name) => {
                    // Its guide's due.
                    library.refresh_guides();
                    match (&mut self.phone, &mut self.settings) {
                        (Some(phone), Some(settings)) => {
                            phone.added(name);
                            settings.touch(now);
                        }
                        _ => self.zap.say(&format!("Added {name}"), now),
                    }
                }
                Update::Doing(..) | Update::Went(..) => {}
            }
        }
        if changed {
            self.settings_changed(library);
        }
        let on = self.tuner.on() || self.second.as_ref().is_some_and(Tuner::on);
        library.playing.store(on, Ordering::Relaxed);
        let look = if library.failed() { LOOK_AGAIN } else { LOOK };
        let due = match self.refreshed {
            Some(last) => now - last > look || (self.zap.current().is_none() && now - last > Duration::from_secs(60)),
            None => self.tuner.playing() || self.zap.current().is_none() || now - started > REFRESH,
        };
        if due && !self.away {
            self.refreshed = Some(now);
            library.refresh();
        }
    }

    fn tour(&mut self, now: Instant, library: &mut Library) {
        let Some(mut tour) = self.tour.take() else { return };
        let result = || {
            let name = self.zap.current().map_or("nothing", |c| c.name.as_str());
            format!("{name}: {}, {}", self.tuner.summary, self.tuner.badges().join(" "))
        };
        match tour.step(now, self.tuner.playing(), result) {
            Some(Do::Press(key)) => {
                self.pressed = Some(now);
                self.key(key, false, library);
            }
            Some(Do::Repeat(key)) => {
                self.key(key, true, library);
            }
            Some(Do::Cut) => {
                log!("cutting the connection");
                self.tuner.cut();
            }
            Some(Do::Logos(on)) => {
                log!("logos: {on}");
                self.logos.on = on;
            }
            None => {}
        }
        if tour.over() {
            tour.results().iter().for_each(|result| log!("tour: {result}"));
            log!("tour finished, {:?} MB used", device::memory_used());
        } else {
            self.tour = Some(tour);
        }
    }

    /// Someone's using the remote now.
    fn stop_tours(&mut self) {
        self.tour = None;
        if self.compare.take().is_some() {
            decoder::Way::SubFloats.start();
        }
    }

    /// Goes on with the comparison, if there is one. Temporary.
    fn compare(&mut self, now: Instant, library: &Library) {
        let Some(compare) = &mut self.compare else { return };
        let Some(what) = compare.step(now, self.tuner.playing()) else { return };
        let shown = |tuner: &Tuner| match tuner.stats() {
            Some(stats) => format!("{} shown, {} dropped", stats.shown, stats.dropped),
            None => "nothing".into(),
        };
        let second = self.second.as_ref().map_or("off".into(), shown);
        log!("compare: main {}, sub {second}. Next, {what:?}", shown(&self.tuner));
        match what {
            compare::Do::Start(way, number) => {
                way.start();
                self.zap.say(&format!("Test {number} of {}", decoder::Way::ALL.len()), now);
                let channels = &self.zap.channels;
                let fits = |at: &usize| {
                    let (Some(current), Some(other)) = (self.zap.current(), channels.get(*at)) else { return false };
                    multi::refusal(&[current], other, channels.connections(other.playlist)).is_none()
                };
                let last = self.zap.previous().and_then(|previous| channels.find(previous));
                let list = channels.members(self.zap.list());
                let here = list.iter().position(|at| Some(*at) == self.zap.at()).unwrap_or(0);
                let found = last.into_iter().chain(list[here..].iter().copied()).chain(list.iter().copied()).find(fits);
                match found {
                    Some(other) => self.pick(other),
                    None => log!("compare: no other channel fits"),
                }
            }
            compare::Do::Swap => {
                for tile in self.multi.iter_mut().flat_map(|multi| &mut multi.tiles) {
                    tile.sound = !tile.sound;
                }
                self.hear();
                self.zap.say("Now the second channel's sound", now);
            }
            compare::Do::Reopen => self.tune_in(Output::Main),
            compare::Do::Leave => {
                let went_on = self.tuner.goes_on();
                self.leave_multi(0, library);
                if went_on {
                    // Opened again anyway, to see that the TV has everything back.
                    self.tune();
                }
            }
            compare::Do::End => {
                self.stop_tours();
                self.zap.say("The tests are done", now);
            }
        }
    }

    fn watch(&mut self, library: &mut Library, started: Instant) -> Result<(), String> {
        let mut shown: Option<Screen> = None;
        let mut size = self.window.size();
        let (mut drawn, mut described) = (false, false);
        loop {
            let now = Instant::now();
            match self.tuner.update(&self.window, now) {
                // Multi-view says how each is doing itself.
                _ if self.multi.is_some() => {}
                Some(Change::Picture) => self.zap.picture(now),
                Some(Change::Trouble) => self.zap.trouble(now),
                None => {}
            }
            if let Some(second) = &mut self.second {
                second.update(&self.window, now);
            }
            while let Some(over) = self.closing.iter().position(Tuner::is_over) {
                self.closing.swap_remove(over).finish(&self.window);
            }
            self.multi.iter_mut().for_each(|multi| multi.tick(now));
            self.refresh(library, started, now);
            self.tend_settings(library, now);
            if let Some(nerds) = &mut self.nerds {
                nerds.update(now, || nerds::Now {
                    format: self.tuner.format(),
                    stats: self.tuner.stats(),
                    opened: self.tuner.picture,
                    window: size,
                    memory: device::memory_used(),
                });
            }
            if self.back.is_some_and(|since| now - since >= HOLD) {
                log!("Back held for {} ms", HOLD.as_millis());
                self.same = Some(now + SAME_HOLD);
                if !self.back_held(library) {
                    return Ok(());
                }
            }
            if !self.away {
                let action = self.zap.tick(now);
                self.act(action, library);
                let did = self.browsing(|browse, w| browse.tick(w));
                self.did(did, library);
                self.want();
                if self.browse.moving() {
                    let seconds = self.frames.next(now);
                    self.browse.glide(seconds);
                } else {
                    self.frames.stop();
                }
                self.tour(now, library);
                self.compare(now, library);
            }

            let screen = self.screen(library, now);
            if !self.away && shown.as_ref() != Some(&screen) {
                self.draw(&screen);
                if !std::mem::replace(&mut drawn, true) {
                    log!("first frame after {} ms", started.elapsed().as_millis());
                }
                shown = Some(screen);
            } else {
                self.pressed = None;
            }
            if !described && (self.tuner.playing() || now - started > REFRESH) {
                describe(&self.window);
                described = true;
            }

            let fading = shown.as_ref().and_then(|s| s.banner.as_ref()).is_some_and(|b| b.opacity < 1.0);
            let faded = shown.as_ref().and_then(|s| s.multi.as_ref()).map_or(0.0, |multi| multi.opacity);
            let moving = fading || self.browse.moving() || (0.01..0.99).contains(&faded);
            let getting = self.zap.current().is_none() && library.busy();
            let other = self.second.as_ref().is_some_and(Tuner::busy) || !self.closing.is_empty();
            let busy = self.tuner.busy()
                || other
                || getting
                || self.tour.is_some()
                || self.compare.is_some()
                || self.guide.waiting();
            let longest = match self.logos.waiting() {
                _ if busy => BUSY,
                true => SOON,
                false => IDLE,
            };
            let nerds = self.nerds.as_ref().and_then(Nerds::wakes);
            let back = self.back.map(|since| since + HOLD);
            let multi = self.multi.as_ref().and_then(|multi| multi.wakes(now));
            let wakes = [self.zap.wakes(), self.browse.wakes(), nerds, back, multi].into_iter().flatten().min();
            let until = wakes.map_or(longest, |at| at.saturating_duration_since(Instant::now()));
            // Drawing waits for the screen, so there's no need to while something moves.
            let mut wait = if moving { Duration::ZERO } else { until.clamp(Duration::from_millis(1), longest) };
            while let Some(event) = self.window.next_event(wait) {
                wait = Duration::ZERO;
                match event {
                    Event::Quit => {
                        log!("the TV asked the app to close");
                        return Ok(());
                    }
                    Event::KeyDown { key, scancode, repeat } => {
                        // The TV says so by itself when the pointer goes.
                        if matches!(key, Key::PointerShown | Key::PointerHidden) {
                            continue;
                        }
                        self.stop_tours();
                        if !repeat {
                            self.pressed = Some(Instant::now());
                        }
                        if matches!(key, Key::Other(_)) {
                            log!("key: code {scancode} {}", key_name(scancode));
                        }
                        if !self.key_down(key, repeat, library) {
                            return Ok(());
                        }
                    }
                    Event::KeyUp { key, .. } => {
                        if !self.key_up(key, library) {
                            return Ok(());
                        }
                    }
                    Event::PointerMoved { x, y } => {
                        self.point(x, y);
                    }
                    Event::PointerButton { button: LEFT_BUTTON, down, x, y } => {
                        self.stop_tours();
                        // Anywhere on the picture is as good as OK.
                        let open = self.browse.is_open() || self.settings.is_some() || self.multi.is_some();
                        let key = if open { self.point(x, y) } else { Some(Key::Ok) };
                        let go = match key {
                            // The settings take it when it's pressed, like the rest of the remote.
                            Some(key) if self.settings.is_some() => !down || self.key(key, false, library),
                            Some(Key::Ok) if !down => self.key_up(Key::Ok, library),
                            Some(key) if down => self.key(key, false, library),
                            _ => true,
                        };
                        if !go {
                            return Ok(());
                        }
                    }
                    Event::Wheel { y } if y != 0 => {
                        let down = y < 0;
                        if self.settings.is_some() {
                            self.settings_key(if down { Key::Down } else { Key::Up }, true, library);
                        } else if self.browse.is_open() {
                            self.browsing(|browse, w| browse.wheel(down, w));
                        } else if self.multi.is_some() {
                            self.multi_key(if down { Key::Down } else { Key::Up }, true, library);
                        } else if !self.key(if down { Key::Down } else { Key::Up }, false, library) {
                            return Ok(());
                        }
                    }
                    Event::Redraw => {
                        shown = None;
                        if size != self.window.size() {
                            size = self.window.size();
                            log!("window: now {}x{}", size.0, size.1);
                            self.tuner.place(&self.window);
                            self.second.iter().for_each(|second| second.place(&self.window));
                        }
                    }
                    Event::Lifecycle(IN_BACKGROUND) => {
                        log!("in the background");
                        self.away = true;
                        self.browsing(|browse, _| browse.close());
                        self.close_settings(library);
                        self.tuner.stop();
                        self.second.iter_mut().for_each(Tuner::stop);
                    }
                    Event::Lifecycle(IN_FRONT) => {
                        log!("in front");
                        shown = None;
                        if std::mem::take(&mut self.away) {
                            match self.multi.as_ref().map(|multi| multi.volumes().map(|(output, _)| output).collect()) {
                                Some(outputs) => Vec::into_iter(outputs).for_each(|output| self.tune_in(output)),
                                None => self.tune(),
                            }
                        }
                        self.zap.trouble(Instant::now());
                        self.refreshed = None;
                    }
                    Event::PointerButton { .. } | Event::Wheel { .. } => {}
                    other => log!("{other:?}"),
                }
            }
        }
    }
}
