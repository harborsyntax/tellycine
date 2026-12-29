//! Tellycine for LG webOS: live TV from your own playlists.

mod banner;
mod browse;
mod channels;
mod decoder;
mod guide;
mod lg;
mod library;
mod log;
mod look;
mod times;
mod tour;
mod tuner;
mod views;
mod zap;

use banner::{Banner, Now, Screen};
use browse::{Browse, Did, View, World};
use channels::{Channels, Mark};
use guide::Guide;
use library::{Library, Update};
use platform::device;
use platform::keys::Key;
use platform::window::{Event, Window, key_name};
use std::process::ExitCode;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tour::{Do, Tour};
use tuner::{Change, Tuner, WHOLE};
use ui::{Canvas, Fonts};
use views::{MINI, Shown};
use zap::{Action, Zap};

const ID: &str = "app.tellycine.webos";
const SIZE: (i32, i32) = (1920, 1080);

/// SDL's numbers for the app having gone to the background, and having come back.
const IN_BACKGROUND: u32 = 260;
const IN_FRONT: u32 = 262;

/// How long to sleep between looks when nothing's happening, and while a channel's opening.
const IDLE: Duration = Duration::from_millis(250);
const BUSY: Duration = Duration::from_millis(10);
/// Playlists aren't refreshed until the first picture's up, or this long after opening.
const REFRESH: Duration = Duration::from_secs(8);
/// How often to see whether a playlist or guide is due, and how soon after one couldn't be read.
const LOOK: Duration = Duration::from_secs(30 * 60);
const LOOK_AGAIN: Duration = Duration::from_secs(5 * 60);
/// How many channels either side have what's on them ready.
const NEAR: usize = 3;
/// A frame that took longer than this was seen to.
const LATE: Duration = Duration::from_millis(25);
/// The pointer's main button.
const LEFT_BUTTON: u8 = 1;

/// Names of what's remembered.
const LAST: &str = "last channel";
const PREVIOUS: &str = "previous channel";
const LIST: &str = "last list";

fn main() -> ExitCode {
    let started = Instant::now();
    let path = log::start(started);
    log!("Tellycine {} for webOS, test build", env!("CARGO_PKG_VERSION"));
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
    let channels = Channels::new(lineup, favourites.collect());
    let window = Window::open("Tellycine", SIZE.0, SIZE.1)?;
    log!("window open");
    let tuner = Tuner::new(&window, ID);
    let canvas = Canvas::new(&window.gl, Fonts::load()?)?;
    let tour = if asked("guide tour") {
        Some(Tour::guide(started))
    } else {
        (asked("tour") || asked("public")).then(|| Tour::new(started))
    };
    let mut app = App {
        window,
        canvas,
        tuner,
        zap: Zap::new(channels, started),
        browse: Browse::new(started),
        guide: Guide::open(&library.file),
        small: false,
        frames: Frames::default(),
        away: false,
        refreshed: None,
        trouble: None,
        tour,
        pressed: None,
    };
    let setting = |name: &str| library.store.setting(name).ok().flatten();
    let read = |name: &str| setting(name).and_then(|text| Mark::read(&text));
    app.zap.set_previous(read(PREVIOUS));
    app.zap.set_list(app.zap.channels.read(&setting(LIST).unwrap_or_default()));
    let action = app.zap.begin(read(LAST).as_ref(), started);
    app.act(action, &library);
    let result = app.watch(&mut library, started);
    app.tuner.finish(&app.window);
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

struct App {
    window: Window,
    canvas: Canvas,
    tuner: Tuner,
    zap: Zap,
    browse: Browse,
    guide: Guide,
    /// The picture's in the guide's corner.
    small: bool,
    frames: Frames,
    /// In the background.
    away: bool,
    /// When playlists were last looked at.
    refreshed: Option<Instant>,
    /// Why the last refresh failed.
    trouble: Option<String>,
    tour: Option<Tour>,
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
                self.tuner.open(&channel.source);
                library.remember(LAST, Mark::of(channel).write());
                library.remember(LIST, self.zap.channels.write(self.zap.list()));
                if let Some(previous) = self.zap.previous() {
                    library.remember(PREVIOUS, previous.write());
                }
            }
        }
        true
    }

    /// Has the channel list or guide do something.
    fn browsing<R>(&mut self, what: impl FnOnce(&mut Browse, World) -> R) -> R {
        let world = World {
            channels: &self.zap.channels,
            guide: &self.guide,
            time: device::now(),
            now: Instant::now(),
            watching: self.zap.at(),
        };
        let done = what(&mut self.browse, world);
        self.zap.browsing = self.browse.is_open();
        done
    }

    /// Does what was decided in the channel list or guide. False once it's time to leave.
    fn did(&mut self, did: Option<Did>, library: &Library) -> bool {
        let now = Instant::now();
        match did {
            None | Some(Did::Closed) => true,
            Some(Did::Back) => {
                let action = self.zap.leave(now);
                self.act(action, library)
            }
            Some(Did::Watch(at, list)) => {
                let action = self.zap.watch(at, list, now);
                library.remember(LIST, self.zap.channels.write(list));
                self.act(action, library)
            }
            Some(Did::Favourite(at, on)) => {
                let Some(channel) = self.zap.channels.get(at).map(Mark::of) else { return true };
                library.set_favourite(channel, on);
                let kept = self.browse.before(&self.zap.channels);
                self.zap.set_favourite(at, on);
                self.browsing(|browse, w| browse.after(kept, w));
                self.zap.say(if on { "Added to favourites" } else { "Removed from favourites" }, now);
                true
            }
        }
    }

    /// A key's been pressed. False once it's time to leave.
    fn key(&mut self, key: Key, repeat: bool, library: &Library) -> bool {
        let now = Instant::now();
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

    fn key_up(&mut self, key: Key, library: &Library) -> bool {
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
        self.browsing(|browse, w| views::point(browse, x, y, w))
    }

    fn screen(&self, now: Instant) -> Screen {
        if self.zap.current().is_none() {
            let notice = match &self.trouble {
                Some(why) => ("Your channels couldn't be read", why.clone()),
                None => ("Getting your channels…", "This takes a moment the first time.".into()),
            };
            return Screen {
                notice: Some((notice.0.into(), notice.1)),
                message: self.zap.message().map(str::to_owned),
                ..Screen::default()
            };
        }
        let (time, trouble) = (device::now(), self.tuner.trouble(now));
        let world = World { channels: &self.zap.channels, guide: &self.guide, time, now, watching: self.zap.at() };
        let browse = Shown::of(&self.browse, world, trouble.clone());
        let opacity = if self.browse.is_open() { 0.0 } else { self.zap.opacity(now) };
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
            banner,
            typed: self.zap.typed().map(|(typed, name)| (typed.to_owned(), name.map(str::to_owned))),
            message: self.zap.message().map(str::to_owned),
            notice: None,
        }
    }

    fn draw(&mut self, screen: &Screen) {
        let small = self.browse.view == Some(View::Guide);
        if self.small && !small {
            // It's under the guide until this is drawn.
            self.tuner.set_area(&self.window, WHOLE);
        }
        // A second time only if it needed more letters than there was room for.
        for _ in 0..2 {
            self.canvas.start(self.window.size());
            screen.draw(&mut self.canvas);
            if !self.canvas.finish(&self.window.gl) {
                break;
            }
        }
        self.window.swap();
        if !self.small && small {
            let [x, y, w, h] = MINI;
            let (across, down) = (SIZE.0 as f32, SIZE.1 as f32);
            self.tuner.set_area(&self.window, [x / across, y / down, w / across, h / down]);
        }
        self.small = small;
        if let Some(pressed) = self.pressed.take() {
            log!("  on screen {:.1} ms after the key", pressed.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Has the programmes read that are on screen, or might be soon.
    fn want(&mut self) {
        let channels = &self.zap.channels;
        let shown = if self.browse.view.is_some() { self.browse.wants() } else { Vec::new() };
        let shown = shown.into_iter().filter_map(|at| channels.get(at));
        self.guide.want(shown.chain(self.zap.current()).chain(self.zap.neighbours(NEAR)));
    }

    /// Looks for playlists and guides that are due, once it won't slow the first channel down.
    fn refresh(&mut self, library: &mut Library, started: Instant, now: Instant) {
        while let Some(update) = library.update() {
            match update {
                Update::Channels(lineup) => {
                    self.trouble = None;
                    let first = self.zap.current().is_none();
                    let kept = self.browse.before(&self.zap.channels);
                    self.zap.set_lineup(lineup);
                    self.browsing(|browse, w| browse.after(kept, w));
                    if first {
                        let action = self.zap.begin(None, now);
                        self.act(action, library);
                    }
                }
                Update::Guide => self.guide.renew(),
                Update::Failed(why) => self.trouble = Some(why),
            }
        }
        library.playing.store(self.tuner.on(), Ordering::Relaxed);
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

    fn tour(&mut self, now: Instant, library: &Library) {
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
            None => {}
        }
        if tour.over() {
            tour.results().iter().for_each(|result| log!("tour: {result}"));
            log!("tour finished, {:?} MB used", device::memory_used());
        } else {
            self.tour = Some(tour);
        }
    }

    fn watch(&mut self, library: &mut Library, started: Instant) -> Result<(), String> {
        let mut shown: Option<Screen> = None;
        let mut size = self.window.size();
        let (mut drawn, mut described) = (false, false);
        loop {
            let now = Instant::now();
            match self.tuner.update(&self.window, now) {
                Some(Change::Picture) => self.zap.picture(now),
                Some(Change::Trouble) => self.zap.trouble(now),
                None => {}
            }
            self.refresh(library, started, now);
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
            }

            let screen = self.screen(now);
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
            let moving = fading || self.browse.moving();
            let busy = self.tuner.busy() || self.zap.current().is_none() || self.tour.is_some() || self.guide.waiting();
            let longest = if busy { BUSY } else { IDLE };
            let wakes = [self.zap.wakes(), self.browse.wakes()].into_iter().flatten().min();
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
                        // The remote is someone's now.
                        self.tour = None;
                        if !repeat {
                            self.pressed = Some(Instant::now());
                        }
                        if matches!(key, Key::Other(_)) {
                            log!("key: code {scancode} {}", key_name(scancode));
                        }
                        if !self.key(key, repeat, library) {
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
                        self.tour = None;
                        // Anywhere on the picture is as good as OK.
                        let key = if self.browse.is_open() { self.point(x, y) } else { Some(Key::Ok) };
                        let go = match key {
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
                        if self.browse.is_open() {
                            self.browsing(|browse, w| browse.wheel(down, w));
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
                        }
                    }
                    Event::Lifecycle(IN_BACKGROUND) => {
                        log!("in the background");
                        self.away = true;
                        self.browsing(|browse, _| browse.close());
                        self.tuner.stop();
                    }
                    Event::Lifecycle(IN_FRONT) => {
                        log!("in front");
                        shown = None;
                        if let (true, Some(channel)) = (std::mem::take(&mut self.away), self.zap.current()) {
                            self.tuner.open(&channel.source);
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
