//! Tries several pictures at once in different ways, for finding out what the TV can do. Temporary.

use crate::decoder::{self, LOUDEST, Share};
use crate::look::{FAINT, TEXT};
use crate::{ID, log};
use platform::keys::Key;
use platform::window::{Event, VideoWindow, Window};
use player::{News, Session, Wanted};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use stream::http::Source;
use ui::{Canvas, Style};

const LASTS: Duration = Duration::from_millis(11_500);
const CLIP: f64 = 14.0;
const TILES: [[f32; 4]; 4] = [
    [96.0, 200.0, 768.0, 432.0],
    [1056.0, 200.0, 768.0, 432.0],
    [96.0, 640.0, 704.0, 396.0],
    [1056.0, 640.0, 704.0, 396.0],
];

struct One {
    clip: usize,
    sound: bool,
    extra: Value,
}

struct Step {
    name: &'static str,
    ones: Vec<One>,
    /// Whether the TV sets aside as much for each as for one on its own.
    alone: bool,
    /// Turns the first and third down halfway.
    quieter: bool,
}

fn sink(kind: &str) -> Value {
    json!({ "avSink": { "videoSink": { "type": kind } } })
}

fn steps() -> Vec<Step> {
    let plain = |clip, sound| One { clip, sound, extra: Value::Null };
    let typed = |clip, sound, kind: &str| One { clip, sound, extra: sink(kind) };
    let soft = |clip| One { clip, sound: true, extra: json!({ "useSoftwareAudioDecoder": true }) };
    let step = |name, ones| Step { name, ones, alone: false, quieter: false };
    vec![
        step("two, plain", vec![plain(1, true), plain(2, false)]),
        step("two, main and sub", vec![typed(1, true, "main_video"), typed(2, false, "sub_video")]),
        step("four, plain", vec![plain(1, true), plain(2, false), plain(3, false), plain(4, false)]),
        step(
            "four: main, sub, graphic, graphic",
            vec![
                typed(1, true, "main_video"),
                typed(2, false, "sub_video"),
                typed(3, false, "graphic"),
                typed(4, false, "graphic"),
            ],
        ),
        step("one, graphic", vec![typed(3, true, "graphic")]),
        step("two, both with sound", vec![plain(1, true), plain(2, true)]),
        Step { quieter: true, ..step("two, both with sound, by software", vec![soft(1), soft(2)]) },
        Step { quieter: true, ..step("four with sound, by software", vec![soft(1), soft(2), soft(3), soft(4)]) },
        Step { alone: true, ..step("two, with room for 4K each", vec![plain(1, true), plain(4, false)]) },
    ]
}

/// Sends the clips beside the app as a live channel would come.
fn serve() -> std::io::Result<u16> {
    let folder = std::env::current_exe()?.parent().map(|p| p.to_owned()).unwrap_or_default();
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let folder = folder.clone();
            std::thread::spawn(move || -> std::io::Result<()> {
                let mut request = [0; 2048];
                let got = socket.read(&mut request)?;
                let clip = String::from_utf8_lossy(&request[..got]).chars().nth(5).unwrap_or('1');
                let clip = std::fs::read(folder.join(format!("clip{clip}.ts")))?;
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\n\r\n")?;
                let started = Instant::now();
                let mut sent = 0;
                while sent < clip.len() {
                    let due = (started.elapsed().as_secs_f64() + 2.0) / CLIP * clip.len() as f64;
                    let until = (due as usize).min(clip.len());
                    socket.write_all(&clip[sent..until])?;
                    sent = until;
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_secs(5));
                Ok(())
            });
        }
    });
    Ok(port)
}

fn draw(window: &Window, canvas: &mut Canvas, title: &str, labels: &[String]) {
    canvas.start(window.size());
    canvas.text(96.0, 100.0, Style::bold(44.0), TEXT, title);
    canvas.text(96.0, 150.0, Style::regular(28.0), FAINT, "Back stops the test");
    for (label, [x, y, _, _]) in labels.iter().zip(TILES) {
        canvas.text(x + 16.0, y + 44.0, Style::bold(30.0), TEXT, label);
    }
    canvas.finish(&window.gl);
    window.swap();
}

/// Waits, and says whether Back was pressed.
fn stopped(window: &Window, wait: Duration) -> bool {
    matches!(window.next_event(wait), Some(Event::KeyDown { key: Key::Back, .. } | Event::Quit))
}

pub fn run(window: &Window, canvas: &mut Canvas) {
    let port = match serve() {
        Ok(port) => port,
        Err(e) => return log!("the clips can't be sent: {e}"),
    };
    let steps = steps();
    let count = steps.len();
    for (i, step) in steps.into_iter().enumerate() {
        let title = format!("Test {} of {count}: {}", i + 1, step.name);
        log!("=== {title}");
        let labels: Vec<String> = step.ones.iter().map(|one| format!("clip {}", one.clip)).collect();
        draw(window, canvas, &title, &labels);
        if !go(window, step, port) {
            break;
        }
    }
    log!("=== done");
    draw(window, canvas, "The test is over. Thank you!", &[]);
    let over = Instant::now();
    while over.elapsed() < Duration::from_secs(5) && !stopped(window, Duration::from_millis(50)) {}
}

struct Playing {
    window: Option<VideoWindow>,
    session: Session,
    share: Share,
    said: usize,
    shown: Option<u128>,
    failed: Option<String>,
}

/// False if it was stopped.
fn go(window: &Window, step: Step, port: u16) -> bool {
    let started = Instant::now();
    let (across, down) = (window.size().0 as f32 / 1920.0, window.size().1 as f32 / 1080.0);
    let mut all = Vec::new();
    for (one, tile) in step.ones.into_iter().zip(TILES) {
        let place = [tile[0] * across, tile[1] * down, tile[2] * across, tile[3] * down].map(|n| n as i32);
        let video = window.open_video().map_err(|e| log!("  window: {e}")).ok();
        let from = if one.clip == 3 { (1280, 720) } else { (1920, 1080) };
        if let Some(Err(e)) = video.as_ref().map(|video| window.place_video(video, from, place)) {
            log!("  window: {e}");
        }
        let id = video.as_ref().map(VideoWindow::id).unwrap_or_default();
        log!("  clip {} in window {id:?} at {place:?}, sound {}, {}", one.clip, one.sound, one.extra);
        let share = Share { alone: step.alone, extra: one.extra, ..Share::default() };
        let source = Source::new(format!("http://127.0.0.1:{port}/{}", one.clip));
        let wanted = if one.sound { Wanted::Usual } else { Wanted::Nothing };
        let theirs = share.clone();
        let session = Session::open(source, wanted, move || decoder::open(ID.into(), id, theirs), None);
        all.push(Playing { window: video, session, share, said: 0, shown: None, failed: None });
    }
    let (mut going, mut turned) = (true, !step.quieter);
    while going && started.elapsed() < LASTS {
        if !turned && started.elapsed() > LASTS / 2 {
            turned = true;
            log!("  turning the first and third down to nothing, and the others to half");
            for (i, one) in all.iter().enumerate() {
                one.share.volume.store(if i % 2 == 0 { 0 } else { LOUDEST / 2 }, Ordering::Relaxed);
            }
        }
        going = !stopped(window, Duration::from_millis(10));
        for (i, one) in all.iter_mut().enumerate() {
            while let Some(told) = one.session.next() {
                let after = told.at.saturating_duration_since(started).as_millis();
                match &told.news {
                    News::Shown => one.shown = Some(after),
                    News::Failed(why) => one.failed = Some(why.clone()),
                    _ => {}
                }
                one.said += 1;
                if one.said < 60 {
                    log!("  {} {after} ms {}", i + 1, format!("{:?}", told.news).chars().take(500).collect::<String>());
                }
            }
        }
    }
    for (i, one) in all.iter().enumerate() {
        let stats = one.session.stats();
        log!(
            "  RESULT {}: first picture {:?} ms, {} shown, {} dropped, failed: {:?}",
            i + 1,
            one.shown,
            stats.shown,
            stats.dropped,
            one.failed
        );
    }
    let closing: Vec<_> = all.into_iter().map(|one| (one.window, one.session.close())).collect();
    for (video, closing) in closing {
        closing.wait();
        if let Some(video) = video {
            window.close_video(video);
        }
    }
    log!("  closed after {} ms", started.elapsed().as_millis());
    going
}
