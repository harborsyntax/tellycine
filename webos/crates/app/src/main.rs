//! Tellycine for LG webOS: live TV from your own playlists.

mod banner;
mod decoder;
mod lg;
mod library;
mod log;
mod tour;
mod tuner;
mod zap;

use banner::{Banner, Screen};
use library::{Library, Update};
use platform::device;
use platform::keys::Key;
use platform::window::{Event, Window, key_name};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use tour::{Do, Tour};
use tuner::{Change, Tuner};
use ui::{Canvas, Fonts};
use zap::{Action, Mark, Zap};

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
/// How often to see whether a playlist's due.
const LOOK: Duration = Duration::from_secs(30 * 60);

/// Names of what's remembered.
const LAST: &str = "last channel";
const PREVIOUS: &str = "previous channel";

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
    let window = Window::open("Tellycine", SIZE.0, SIZE.1)?;
    log!("window open");
    let tuner = Tuner::new(&window, ID);
    let canvas = Canvas::new(&window.gl, Fonts::load()?)?;
    let mut app = App {
        window,
        canvas,
        tuner,
        zap: Zap::new(started),
        away: false,
        refreshed: None,
        trouble: None,
        tour: (asked("tour") || asked("public")).then(|| Tour::new(started)),
        pressed: None,
    };
    app.zap.set_lineup(lineup);
    let read = |name: &str| library.store.setting(name).ok().flatten().and_then(|text| Mark::read(&text));
    app.zap.set_previous(read(PREVIOUS));
    let action = app.zap.begin(read(LAST).as_ref(), started);
    app.act(action, &library);
    let result = app.watch(&mut library, started);
    app.tuner.finish(&app.window);
    result
}

struct App {
    window: Window,
    canvas: Canvas,
    tuner: Tuner,
    zap: Zap,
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
            Some(Action::Open) => {
                let Some(channel) = self.zap.current() else { return true };
                log!("channel {}: {}", self.zap.number().unwrap_or(0), channel.name);
                self.tuner.open(&channel.source);
                library.remember(LAST, Mark::of(channel).write());
                if let Some(previous) = self.zap.previous() {
                    library.remember(PREVIOUS, previous.write());
                }
            }
        }
        true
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
        let opacity = self.zap.opacity(now);
        let banner = self.zap.current().filter(|_| opacity > 0.0).map(|channel| {
            let (hours, minutes) = device::clock();
            let places: Vec<&str> = [self.zap.category(), self.zap.playlist()].into_iter().flatten().collect();
            Banner {
                number: self.zap.number(),
                name: channel.name.clone(),
                category: places.join("  ·  "),
                badges: self.tuner.badges(),
                trouble: self.tuner.trouble(now),
                previous: self.zap.previous().map(|p| p.name.clone()),
                clock: format!("{hours:02}:{minutes:02}"),
                opacity,
            }
        });
        Screen {
            banner,
            typed: self.zap.typed().map(|(typed, name)| (typed.to_owned(), name.map(str::to_owned))),
            message: self.zap.message().map(str::to_owned),
            notice: None,
        }
    }

    fn draw(&mut self, screen: &Screen) {
        // A second time only if it needed more letters than there was room for.
        for _ in 0..2 {
            self.canvas.start(self.window.size());
            screen.draw(&mut self.canvas);
            if !self.canvas.finish(&self.window.gl) {
                break;
            }
        }
        self.window.swap();
        if let Some(pressed) = self.pressed.take() {
            log!("  on screen {:.1} ms after the key", pressed.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// Looks for playlists that are due, once it won't slow the first channel down.
    fn refresh(&mut self, library: &mut Library, started: Instant, now: Instant) {
        while let Some(update) = library.update() {
            match update {
                Update::Channels(lineup) => {
                    self.trouble = None;
                    let first = self.zap.current().is_none();
                    self.zap.set_lineup(lineup);
                    if first {
                        let action = self.zap.begin(None, now);
                        self.act(action, library);
                    }
                }
                Update::Failed(why) => self.trouble = Some(why),
            }
        }
        let due = match self.refreshed {
            Some(last) => now - last > LOOK || (self.zap.current().is_none() && now - last > Duration::from_secs(60)),
            None => self.tuner.playing() || self.zap.current().is_none() || now - started > REFRESH,
        };
        if due && !self.away {
            self.refreshed = Some(now);
            library.refresh();
        }
    }

    fn guide(&mut self, now: Instant, library: &Library) {
        let Some(mut tour) = self.tour.take() else { return };
        let result = || {
            let name = self.zap.current().map_or("nothing", |c| c.name.as_str());
            format!("{name}: {}, {}", self.tuner.summary, self.tuner.badges().join(" "))
        };
        match tour.step(now, self.tuner.playing(), result) {
            Some(Do::Press(key)) => {
                self.pressed = Some(now);
                let action = self.zap.key(key, false, now);
                self.act(action, library);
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
                self.guide(now, library);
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
            let busy = self.tuner.busy() || self.zap.current().is_none() || self.tour.is_some();
            let longest = if busy { BUSY } else { IDLE };
            let until = self.zap.wakes().map_or(longest, |at| at.saturating_duration_since(Instant::now()));
            // Drawing waits for the screen, so there's no need to while something moves.
            let mut wait = if fading { Duration::ZERO } else { until.clamp(Duration::from_millis(1), longest) };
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
                        let now = Instant::now();
                        // The remote is someone's now.
                        self.tour = None;
                        self.pressed = Some(now);
                        if matches!(key, Key::Other(_)) {
                            log!("key: code {scancode} {}", key_name(scancode));
                        }
                        let action = self.zap.key(key, repeat, now);
                        if !self.act(action, library) {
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
                    Event::KeyUp { .. } | Event::PointerMoved { .. } | Event::PointerButton { .. } => {}
                    other => log!("{other:?}"),
                }
            }
        }
    }
}
