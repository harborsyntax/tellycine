//! Tellycine for LG webOS. For now, a test of the TV rather than an app: it plays test channels in a
//! video window behind its own, and logs how long each step of changing channel takes.

mod channels;
mod draw;
mod frames;
mod log;
mod own;
mod play;
mod tour;

use channels::Channel;
use draw::{Colour, Draw};
use frames::Frames;
use own::{OwnPlay, TRIALS};
use platform::device;
use platform::keys::Key;
use platform::window::{Event, Window, key_name};
use play::{Playback, TvPlay};
use std::process::ExitCode;
use std::time::{Duration, Instant};
use tour::Tour;

const ID: &str = "app.tellycine.webos";
const SIZE: (i32, i32) = (1920, 1080);
const REFRESH: Duration = Duration::from_micros(16_667);
/// Back twice within this closes the app.
const BACK_TWICE: Duration = Duration::from_millis(1500);
const TEST: Duration = Duration::from_secs(5);

/// SDL's numbers for the app having gone to the background, and having come back.
const IN_BACKGROUND: u32 = 260;
const IN_FRONT: u32 = 262;

const PANEL: Colour = [0.07, 0.05, 0.04, 0.92];
const TITLE: Colour = [1.0, 0.72, 0.3, 1.0];
const TEXT: Colour = [0.95, 0.92, 0.88, 1.0];
const FAINT: Colour = [0.7, 0.66, 0.6, 1.0];

/// The frame-rate test: a bar crossing the screen for a few seconds.
struct Test {
    started: Instant,
    last: Instant,
    frames: Frames,
}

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
}

fn run(started: Instant) -> Result<(), String> {
    let window = Window::open("Tellycine", SIZE.0, SIZE.1)?;
    let mut draw = Draw::new(&window.gl)?;
    draw.finish(&window.gl, window.size());
    window.swap();
    log!("first frame after {} ms", started.elapsed().as_millis());
    describe(&window);

    let file = std::env::current_exe().map(|exe| exe.with_file_name("channels.txt")).unwrap_or_default();
    let (channels, own) = channels::load(&file);
    log!("{} channels, {}", channels.len(), if own { "from channels.txt" } else { "the public test streams" });
    // The TV passes what the app was launched with as JSON.
    let asked = |what: &str| std::env::args().skip(1).any(|a| a.contains(&format!("\"{what}\"")));
    let mut own = !asked("lg");
    let mut play = player(&window, own);
    let mut channel = 0;
    if let Some(play) = &mut play {
        play.start(channel, &channels);
    }
    let now = Instant::now();
    let tour = if asked("trials") {
        Some(Tour::of_trials(channels.len(), TRIALS.len(), now))
    } else {
        asked("tour").then(|| Tour::new(channels.len(), now))
    };
    let result = watch(&window, &mut draw, &channels, &mut channel, &mut play, &mut own, tour);
    if let Some(play) = play {
        play.finish(&window);
    }
    result
}

type Player = Option<Box<dyn Playback>>;

/// Our own stream reader, or LG's player for everything.
fn player(window: &Window, own: bool) -> Player {
    log!("playing with {}", if own { "our own reader" } else { "LG's player" });
    let play = if own {
        OwnPlay::new(window, ID).map(|p| Box::new(p) as Box<dyn Playback>)
    } else {
        TvPlay::new(window, ID).map(|p| Box::new(p) as Box<dyn Playback>)
    };
    play.map_err(|e| log!("no video: {e}")).ok()
}

fn watch(
    window: &Window,
    draw: &mut Draw,
    channels: &[Channel],
    channel: &mut usize,
    play: &mut Player,
    own: &mut bool,
    mut tour: Option<Tour>,
) -> Result<(), String> {
    let mut last_back: Option<Instant> = None;
    let mut test: Option<Test> = None;
    let mut result = String::new();
    let mut panel = true;
    let mut away = false;
    let mut changed = true;
    let mut size = window.size();
    let mut reported = false;

    loop {
        if let Some(play) = play {
            changed |= play.update(window, channels);
        }
        if let (Some(running), Some(play), false) = (&mut tour, &mut *play, away) {
            match running.step(Instant::now(), play.playing(), play.status()) {
                Some(Some((next, trial))) => {
                    *channel = next;
                    changed = true;
                    play.trial(trial);
                    play.start(next, channels);
                }
                Some(None) => {
                    for ((channel, trial), result) in running.results() {
                        log!("tour: channel {} {}, {}: {result}", channel + 1, channels[*channel].name, TRIALS[*trial]);
                    }
                    play.trial(0);
                    log!("tour finished, {:?} MB used", device::memory_used());
                    tour = None;
                }
                None => {}
            }
        }
        if changed || test.is_some() {
            if panel {
                let status = play.as_ref().map_or("No video", |p| p.status());
                paint(draw, *channel, &channels[*channel].name, *own, status, &result);
            }
            if let Some(test) = &test {
                let along = test.started.elapsed().as_secs_f32() / TEST.as_secs_f32();
                draw.rect([along * 1880.0, 700.0, 40.0, 40.0], TITLE);
            }
            draw.finish(&window.gl, window.size());
            window.swap();
            changed = false;
        }
        if let Some(t) = &mut test {
            let now = Instant::now();
            t.frames.add(now - t.last);
            t.last = now;
            if now - t.started >= TEST {
                if let Some(s) = t.frames.summary(REFRESH) {
                    result = format!(
                        "{:.1} frames a second, {} missed, slowest {} ms",
                        s.per_second,
                        s.missed,
                        s.worst.as_millis()
                    );
                    log!("drawing test: {result}, {:?} MB used", device::memory_used());
                }
                test = None;
                changed = true;
            }
        }
        let playing = play.as_ref().is_none_or(|p| p.playing());
        if playing && !reported {
            // Kept until the picture is up, so it doesn't slow the first channel down.
            device::report().iter().for_each(|line| log!("{line}"));
            reported = true;
        }

        // While testing, only take what's already waiting. Otherwise sleep until a key is pressed,
        // looking often for the player's news while a channel opens.
        let mut wait = Duration::from_millis(match (&test, playing) {
            (Some(_), _) => 0,
            (None, false) => 15,
            (None, true) => 250,
        });
        while let Some(event) = window.next_event(wait) {
            wait = Duration::ZERO;
            match event {
                Event::Quit => {
                    log!("the TV asked the app to close");
                    return Ok(());
                }
                Event::KeyDown { key, scancode, repeat } => {
                    changed = true;
                    let count = channels.len();
                    let next = match key {
                        Key::ChannelUp | Key::Up => Some((*channel + 1) % count),
                        Key::ChannelDown | Key::Down => Some((*channel + count - 1) % count),
                        Key::Digit(n) => Some((n as usize).wrapping_sub(1)).filter(|n| *n < count),
                        _ => None,
                    };
                    match key {
                        _ if repeat => {}
                        Key::Back => {
                            if last_back.is_some_and(|t| t.elapsed() < BACK_TWICE) {
                                return Ok(());
                            }
                            last_back = Some(Instant::now());
                        }
                        Key::Ok if test.is_none() => {
                            let now = Instant::now();
                            test = Some(Test { started: now, last: now, frames: Frames::default() });
                        }
                        Key::Green => panel = !panel,
                        Key::Red => {
                            if let Some(play) = play.take() {
                                play.finish(window);
                            }
                            *own = !*own;
                            *play = player(window, *own);
                            if let Some(play) = play {
                                play.start(*channel, channels);
                            }
                            tour = None;
                        }
                        Key::Blue if play.is_some() => {
                            let new = Tour::new(count, Instant::now());
                            *channel = new.first().0;
                            if let Some(play) = play {
                                play.start(*channel, channels);
                            }
                            tour = Some(new);
                        }
                        _ if next.is_none() => log!("key: {key:?}, code {scancode} {}", key_name(scancode)),
                        _ => {}
                    }
                    if let (Some(next), Some(play), false) = (next, &mut *play, repeat) {
                        *channel = next;
                        play.start(next, channels);
                        // Someone has taken over.
                        tour = None;
                    }
                }
                Event::Redraw => {
                    changed = true;
                    if size != window.size() {
                        size = window.size();
                        log!("window: now {}x{}", size.0, size.1);
                    }
                }
                Event::Lifecycle(IN_BACKGROUND) => {
                    log!("in the background");
                    away = true;
                    if let Some(play) = play {
                        play.stop();
                    }
                }
                Event::Lifecycle(IN_FRONT) => {
                    log!("in front");
                    changed = true;
                    if let (true, Some(play)) = (std::mem::take(&mut away), &mut *play) {
                        play.start(*channel, channels);
                    }
                }
                Event::KeyUp { .. } | Event::PointerMoved { .. } | Event::PointerButton { .. } => {}
                other => log!("{other:?}"),
            }
        }
    }
}

fn paint(draw: &mut Draw, channel: usize, name: &str, own: bool, status: &str, result: &str) {
    draw.rect([80.0, 780.0, 1760.0, 240.0], PANEL);
    draw.text(120.0, 810.0, 5.0, TITLE, &format!("{} {name}", channel + 1));
    let status = format!("{}: {status}", if own { "Ours" } else { "LG's" });
    let status: String = status.chars().take(70).collect();
    draw.text(120.0, 870.0, 3.0, TEXT, &status);
    draw.text(120.0, 910.0, 3.0, TEXT, result);
    draw.text(
        120.0,
        970.0,
        2.0,
        FAINT,
        "CH up/down: channel   Red: ours or LG's player   Green: hide this   Blue: play each   OK: drawing test   Back twice: close",
    );
}
