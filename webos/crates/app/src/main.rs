//! Tellycine for LG webOS. For now, a test of the TV rather than an app: it opens a see-through
//! window, shows and logs every key on the remote, says what the TV offers and measures how
//! smoothly it draws.

mod draw;
mod frames;
mod log;

use draw::{Colour, Draw};
use frames::Frames;
use platform::device;
use platform::keys::Key;
use platform::window::{Event, Window, key_name};
use std::collections::VecDeque;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const SIZE: (i32, i32) = (1920, 1080);
const REFRESH: Duration = Duration::from_micros(16_667);
/// Back twice within this closes the app.
const BACK_TWICE: Duration = Duration::from_millis(1500);
const TEST: Duration = Duration::from_secs(5);
const LINES: usize = 16;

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
    let mut lines: VecDeque<String> = VecDeque::new();
    let mut last_back: Option<Instant> = None;
    let mut test: Option<Test> = None;
    let mut result = String::from("Press OK to test how smoothly it draws");
    let mut first = true;
    let mut changed = true;
    let mut size = window.size();

    loop {
        if changed || test.is_some() {
            paint(&mut draw, &lines, &result, test.as_ref());
            draw.finish(&window.gl, window.size());
            window.swap();
            changed = false;
        }
        if first {
            // Before anything slower, so this is how long the app takes to appear.
            log!("first frame after {} ms", started.elapsed().as_millis());
            describe(&window);
            device::report().iter().for_each(|line| log!("{line}"));
            first = false;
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

        // While testing, only take what's already waiting; otherwise sleep until something happens.
        let mut wait = if test.is_some() { Duration::ZERO } else { Duration::from_secs(1) };
        while let Some(event) = window.next_event(wait) {
            wait = Duration::ZERO;
            match event {
                Event::Quit => {
                    log!("the TV asked the app to close");
                    return Ok(());
                }
                Event::KeyDown { key, scancode, repeat } => {
                    let line = format!(
                        "{key:?}  code {scancode} {}{}",
                        key_name(scancode),
                        if repeat { "  held" } else { "" }
                    );
                    log!("key down: {line}");
                    lines.push_front(line);
                    lines.truncate(LINES);
                    changed = true;
                    match key {
                        Key::Back if !repeat => {
                            if last_back.is_some_and(|t| t.elapsed() < BACK_TWICE) {
                                return Ok(());
                            }
                            last_back = Some(Instant::now());
                        }
                        Key::Ok if !repeat && test.is_none() => {
                            let now = Instant::now();
                            test = Some(Test { started: now, last: now, frames: Frames::default() });
                        }
                        _ => {}
                    }
                }
                Event::PointerMoved { .. } => {}
                Event::Redraw => {
                    changed = true;
                    if size != window.size() {
                        size = window.size();
                        log!("window: now {}x{}", size.0, size.1);
                    }
                }
                other => log!("{other:?}"),
            }
        }
    }
}

fn paint(draw: &mut Draw, lines: &VecDeque<String>, result: &str, test: Option<&Test>) {
    draw.rect([80.0, 60.0, 1100.0, 960.0], PANEL);
    draw.text(120.0, 100.0, 6.0, TITLE, "Tellycine");
    draw.text(120.0, 170.0, 3.0, FAINT, "Test build for LG webOS");
    draw.text(120.0, 230.0, 3.0, TEXT, "Press every key on the remote.");
    draw.text(120.0, 270.0, 3.0, TEXT, "Back twice closes the app.");
    draw.text(120.0, 310.0, 3.0, TEXT, if test.is_some() { "Testing..." } else { result });
    for (i, line) in lines.iter().enumerate() {
        let colour = if i == 0 { TITLE } else { FAINT };
        draw.text(120.0, 380.0 + i as f32 * 38.0, 3.0, colour, line);
    }
    // The right of the screen is left see-through, apart from a frame round it.
    for area in [
        [1240.0, 60.0, 600.0, 4.0],
        [1240.0, 394.0, 600.0, 4.0],
        [1240.0, 60.0, 4.0, 338.0],
        [1836.0, 60.0, 4.0, 338.0],
    ] {
        draw.rect(area, TITLE);
    }
    draw.text(1240.0, 420.0, 3.0, FAINT, "See-through, for video");
    if let Some(test) = test {
        let along = test.started.elapsed().as_secs_f32() / TEST.as_secs_f32();
        draw.rect([along * 1880.0, 1030.0, 40.0, 40.0], TITLE);
    }
}
