//! Plays short real streams from a server on this computer into a stand-in for the TV's decoder.

use player::{Closing, Decoder, Event, Fed, Format, Kind, News, Session, Turns, Wanted};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stream::audio::Sound;
use stream::http::Source;
use stream::ts::{Codec, Item};

/// Serves a file, then holds the connection open as a live channel would.
fn serve(name: &str) -> String {
    serve_data(file(name))
}

fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../stream/tests/data/{name}.ts", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn serve_data(data: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/live.ts", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            let _ = socket.read(&mut [0; 1024]);
            let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp2t\r\n\r\n");
            let _ = socket.write_all(&data);
            let _ = socket.read(&mut [0; 1]);
        }
    });
    address
}

#[derive(Debug, PartialEq, Clone)]
enum Did {
    Load(Format),
    Play,
    Feed(Kind, i64),
    Unload,
}

struct Pretend {
    did: Arc<Mutex<Vec<Did>>>,
    events: Option<Sender<Event>>,
    offers: usize,
    /// Never shows a picture.
    stuck: bool,
}

impl Decoder for Pretend {
    fn load(&mut self, format: &Format, events: Sender<Event>) -> Result<(), String> {
        self.did.lock().unwrap().push(Did::Load(format.clone()));
        events.send(Event::Loaded).unwrap();
        self.events = Some(events);
        Ok(())
    }

    fn play(&mut self) {
        self.did.lock().unwrap().push(Did::Play);
        let events = self.events.as_ref().unwrap();
        events.send(Event::Playing).unwrap();
        if !self.stuck {
            events.send(Event::At(0)).unwrap();
        }
    }

    fn feed(&mut self, kind: Kind, time: i64, _: &[u8]) -> Fed {
        // Full every third time, so everything has to be offered again.
        self.offers += 1;
        if self.offers.is_multiple_of(3) {
            return Fed::Full;
        }
        self.did.lock().unwrap().push(Did::Feed(kind, time));
        Fed::Taken
    }

    fn unload(&mut self) {
        self.did.lock().unwrap().push(Did::Unload);
    }
}

fn open(address: String, did: &Arc<Mutex<Vec<Did>>>, after: Vec<Closing>) -> Session {
    open_in_turn(address, did, after, false, &Turns::default())
}

fn open_in_turn(
    address: String,
    did: &Arc<Mutex<Vec<Did>>>,
    after: Vec<Closing>,
    stuck: bool,
    turns: &Turns,
) -> Session {
    let did = did.clone();
    let decoder = move || Ok(Box::new(Pretend { did, events: None, offers: 0, stuck }) as Box<dyn Decoder>);
    Session::open(Source::new(address), Wanted::Usual, decoder, after, turns.clone())
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(5), "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn times(did: &[Did], kind: Kind) -> Vec<i64> {
    did.iter()
        .filter_map(|d| if let Did::Feed(k, t) = d { (*k == kind).then_some(t / 1_000_000) } else { None })
        .collect()
}

#[test]
fn a_stream_is_fed_in_order_from_its_first_picture() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(serve("h264-720p-aac"), &did, Vec::new());
    wait("the pictures", || times(&did.lock().unwrap(), Kind::Video).len() == 19);
    let mut playing = false;
    while let Some(told) = session.next() {
        playing |= matches!(told.news, News::Shown);
        assert!(!matches!(told.news, News::Failed(_)), "{told:?}");
    }
    assert!(playing);
    session.close().wait();
    let did = did.lock().unwrap();
    let Did::Load(format) = &did[0] else { panic!("{:?}", did[0]) };
    assert_eq!((format.video, format.audio.unwrap().0), (Codec::H264, Codec::Aac));
    assert_eq!(did[1], Did::Play);
    // Decoding order, so not in order of time; ffprobe gives the same.
    assert_eq!(times(&did, Kind::Video)[..6], [0, 80, 40, 20, 60, 160]);
    let sound = times(&did, Kind::Audio);
    assert!(!sound.is_empty() && sound.is_sorted() && sound[0] >= 0, "{sound:?}");
    assert_eq!(did.last(), Some(&Did::Unload));
}

#[test]
fn the_old_channel_lets_go_of_the_decoder_before_the_new_one_takes_it() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let first = open(serve("h264-720p-aac"), &did, Vec::new());
    wait("the first channel", || did.lock().unwrap().len() > 5);
    let second = open(serve("hevc-2160p-hdr10-eac3"), &did, vec![first.close()]);
    wait("the second channel", || did.lock().unwrap().iter().filter(|d| matches!(d, Did::Load(_))).count() == 2);
    second.close().wait();
    let did = did.lock().unwrap();
    let order: Vec<_> = did.iter().filter(|d| matches!(d, Did::Load(_) | Did::Unload)).collect();
    assert!(matches!(order[..], [Did::Load(_), Did::Unload, Did::Load(_), Did::Unload]), "{order:?}");
}

#[test]
fn mpeg_sound_is_decoded_first() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(serve("h264-1080i-mp2"), &did, Vec::new());
    wait("the sound", || times(&did.lock().unwrap(), Kind::Audio).len() > 5);
    let mut sounds = None;
    while let Some(told) = session.next() {
        if let News::Sounds(tracks, playing) = told.news {
            sounds = Some((tracks.len(), playing));
        }
    }
    assert_eq!(sounds, Some((1, Some(0))));
    let stats = session.stats();
    assert_eq!((stats.read / 188, stats.lost, stats.drops), (112, 0, 0));
    session.close().wait();
    let did = did.lock().unwrap();
    let Did::Load(format) = &did[0] else { panic!("{:?}", did[0]) };
    assert_eq!(format.audio, Some((Codec::MpegAudio, Sound { channels: 2, rate: 48_000 })));
    // It's made into Dolby Digital, whose frames are 32 ms.
    let sound = times(&did, Kind::Audio);
    assert!(sound.windows(2).all(|w| w[1] - w[0] == 32), "{sound:?}");
}

#[test]
fn a_picture_labelled_as_something_else_is_played_as_what_it_is() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(serve("mpeg2-as-h264"), &did, Vec::new());
    wait("the pictures", || times(&did.lock().unwrap(), Kind::Video).len() > 5);
    session.close().wait();
    let did = did.lock().unwrap();
    let Did::Load(format) = &did[0] else { panic!("{:?}", did[0]) };
    assert_eq!((format.video, format.picture.width, format.picture.height), (Codec::Mpeg2, 720, 576));
}

/// The last time in a stream's pictures and in its sound, in milliseconds.
fn last_times(name: &str) -> [i64; 2] {
    let items = stream::ts::Demuxer::default().feed(&file(name));
    let packets = || items.iter().filter_map(|item| if let Item::Packet(p) = item { Some(p) } else { None });
    [256, 257].map(|pid| packets().filter(|p| p.pid == pid).filter_map(|p| p.pts).max().unwrap() / 90)
}

#[test]
fn sound_on_a_clock_of_its_own_goes_with_the_picture() {
    // Its times are 571 seconds behind the picture's and ahead of them, and ffmpeg has passed them on
    // twice, holding back whichever's later each time.
    for (name, by) in [("h264-mp2-behind", 571_000), ("h264-mp2-ahead", -571_000)] {
        let did = Arc::new(Mutex::new(Vec::new()));
        let session = open(serve(name), &did, Vec::new());
        let [picture, sound] = last_times(name);
        let last = |kind| times(&did.lock().unwrap(), kind).last().copied().unwrap_or(0);
        // How far apart the last of each are, which should be as they were to begin with.
        let apart = || last(Kind::Audio) - last(Kind::Video);
        let meant = sound + by - picture;
        wait("the last picture", || last(Kind::Video) > 4000);
        wait("the sound that goes with it", || apart() > meant - 300);
        std::thread::sleep(Duration::from_millis(100));
        session.close().wait();
        assert!((apart() - meant).abs() < 300, "{name} is {} ms apart, not {meant}", apart());
        // There's sound from the start, and nothing missing from it.
        let sound = times(&did.lock().unwrap(), Kind::Audio);
        assert!(sound[0] < 200 && sound.windows(2).all(|w| w[1] - w[0] == 32), "{name}: {sound:?}");
        println!("{name}: {} ms apart, not {meant}, and sound from {}", apart(), sound[0]);
    }
}

/// Plays five and a half seconds of a stream whose sound only starts this far through it. Gives the
/// sound it started with, whether it said that the sound came later, and what it said about it.
fn with_late_sound(from: f64) -> (Option<Codec>, bool, Option<String>) {
    let whole = file("h264-5s-aac");
    let count = whole.len() / 188;
    let is_sound = |packet: &[u8]| (packet[1] & 0x1F, packet[2]) == (1, 1);
    let kept = whole.chunks(188).enumerate().filter(|(i, p)| !is_sound(p) || *i as f64 >= from * count as f64);
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(serve_data(kept.flat_map(|(_, p)| p.to_vec()).collect()), &did, Vec::new());
    wait("the pictures", || times(&did.lock().unwrap(), Kind::Video).len() >= 130);
    session.cut();
    let (mut started, mut came, mut said) = (None, false, None);
    while let Some(told) = session.next() {
        match told.news {
            News::Format(format) => started = Some(format.audio.map(|(codec, _)| codec)),
            News::SoundCame => came = true,
            News::Step(step) if step.starts_with("no sound") => said = Some(step),
            _ => {}
        }
    }
    session.close().wait();
    (started.expect("it started"), came, said)
}

#[test]
fn wrapped_sound_is_given_as_plain() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(serve("h264-latm"), &did, Vec::new());
    wait("the sound", || times(&did.lock().unwrap(), Kind::Audio).len() > 50);
    session.close().wait();
    let did = did.lock().unwrap();
    let Did::Load(format) = &did[0] else { panic!("{:?}", did[0]) };
    assert_eq!(format.audio, Some((Codec::Aac, Sound { channels: 2, rate: 48_000 })));
    let sound = times(&did, Kind::Audio);
    assert!(sound.windows(2).all(|w| (20..=23).contains(&(w[1] - w[0]))), "{sound:?}");
}

#[test]
fn sound_thats_a_little_late_is_waited_for() {
    assert_eq!(with_late_sound(0.0), (Some(Codec::Aac), false, None));
    // More than 25 pictures in.
    assert_eq!(with_late_sound(0.45), (Some(Codec::Aac), false, None));
}

#[test]
fn sound_that_comes_later_still_is_told() {
    let (started, came, said) = with_late_sound(0.8);
    assert_eq!((started, came), (None, true));
    assert_eq!(said.unwrap(), "no sound in the first 3000 ms, so it starts without: none came");
    let (started, came, _) = with_late_sound(1.0);
    assert_eq!((started, came), (None, false));
}

#[test]
fn quick_changes_never_touch_the_decoder() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let address = serve("h264-720p-aac");
    let mut closing = Vec::new();
    for _ in 0..10 {
        closing = vec![open("http://127.0.0.1:9/nothing.ts".into(), &did, closing).close()];
    }
    let last = open(address, &did, closing);
    wait("the last channel", || times(&did.lock().unwrap(), Kind::Video).len() > 5);
    last.close().wait();
    let loads = did.lock().unwrap().iter().filter(|d| matches!(d, Did::Load(_))).count();
    assert_eq!(loads, 1);
}

#[test]
fn a_dead_channel_says_why() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open("http://127.0.0.1:9/user/pass/1.ts".into(), &did, Vec::new());
    let mut failed = None;
    wait("the failure", || {
        while let Some(told) = session.next() {
            if let News::Failed(why) = told.news {
                failed = Some(why);
            }
        }
        failed.is_some()
    });
    assert_eq!(failed.unwrap(), "the server refused the connection");
    assert!(did.lock().unwrap().is_empty());
}

/// Takes nothing, as a paused decoder does.
struct Stuck;

impl Decoder for Stuck {
    fn load(&mut self, _: &Format, events: Sender<Event>) -> Result<(), String> {
        events.send(Event::Loaded).map_err(|e| e.to_string())
    }

    fn play(&mut self) {}

    fn feed(&mut self, _: Kind, _: i64, _: &[u8]) -> Fed {
        Fed::Full
    }

    fn unload(&mut self) {}
}

/// Takes everything and never starts, as the TV's can with sound it doesn't like.
struct Silent;

impl Decoder for Silent {
    fn load(&mut self, _: &Format, events: Sender<Event>) -> Result<(), String> {
        events.send(Event::Loaded).map_err(|e| e.to_string())
    }

    fn play(&mut self) {}

    fn feed(&mut self, _: Kind, _: i64, _: &[u8]) -> Fed {
        Fed::Taken
    }

    fn unload(&mut self) {}
}

#[test]
fn sound_that_stops_a_channel_starting_is_told() {
    // Five seconds of pictures, with the sound of another stream that's MPEG's, over and over.
    let is_sound = |packet: &&[u8]| (packet[1] & 0x1F, packet[2]) == (1, 1);
    let (pictures, mpeg) = (file("h264-5s-aac"), file("h264-1080i-mp2"));
    let sound: Vec<&[u8]> = mpeg.chunks(188).filter(is_sound).collect();
    let data = pictures.chunks(188).filter(|p| !is_sound(p)).enumerate();
    let data = data.flat_map(|(i, p)| [p, sound[i % sound.len()]].concat()).collect();
    let session = Session::open(
        Source::new(serve_data(data)),
        Wanted::Usual,
        || Ok(Box::new(Silent)),
        Vec::new(),
        Turns::default(),
    );
    let (mut kind, mut stuck) = (None, false);
    wait("it to be told", || {
        while let Some(told) = session.next() {
            match told.news {
                News::Format(format) => kind = format.audio.map(|(codec, _)| codec),
                News::SoundStuck => stuck = true,
                _ => {}
            }
        }
        stuck
    });
    assert_eq!(kind, Some(Codec::MpegAudio));
    session.close().wait();
}

#[test]
fn a_channel_can_be_played_without_its_sound() {
    let did = Arc::new(Mutex::new(Vec::new()));
    let pretend = did.clone();
    let decoder =
        move || Ok(Box::new(Pretend { did: pretend, events: None, offers: 0, stuck: false }) as Box<dyn Decoder>);
    let session =
        Session::open(Source::new(serve("h264-720p-aac")), Wanted::Nothing, decoder, Vec::new(), Turns::default());
    wait("the pictures", || times(&did.lock().unwrap(), Kind::Video).len() == 19);
    session.close().wait();
    let did = did.lock().unwrap();
    assert!(matches!(&did[0], Did::Load(format) if format.audio.is_none()));
    assert!(times(&did, Kind::Audio).is_empty());
}

#[test]
fn a_provider_that_sends_a_long_backlog_doesnt_fill_the_memory() {
    let data = std::fs::read(format!("{}/../stream/tests/data/mpeg2-576i-ac3.ts", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/live.ts", listener.local_addr().unwrap());
    let sent = Arc::new(Mutex::new(0));
    let count = sent.clone();
    std::thread::spawn(move || {
        let mut socket = listener.accept().unwrap().0;
        let _ = socket.read(&mut [0; 1024]);
        let _ = socket.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
        while socket.write_all(&data).is_ok() {
            *count.lock().unwrap() += data.len();
        }
    });
    let session =
        Session::open(Source::new(address), Wanted::Usual, || Ok(Box::new(Stuck)), Vec::new(), Turns::default());
    let mut last = 0;
    wait("the server to be held back", || {
        std::thread::sleep(Duration::from_millis(300));
        let now = *sent.lock().unwrap();
        now > 0 && std::mem::replace(&mut last, now) == now
    });
    session.close().wait();
    // What the app keeps, and what the two ends of the connection hold.
    assert!((20..40).contains(&(last / 1024 / 1024)), "{last} bytes were taken");
}

#[test]
fn a_stream_that_drops_carries_on_where_it_was() {
    let data = std::fs::read(format!("{}/../stream/tests/data/h264-720p-aac.ts", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/live.ts", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        // Hangs up partway, refuses once, then sends what it has from the start, as providers do.
        for (status, sent) in [("200 OK", data.len() * 2 / 3), ("503 Busy", 0), ("200 OK", data.len())] {
            let mut socket = listener.accept().unwrap().0;
            let _ = socket.read(&mut [0; 1024]);
            let _ = socket.write_all(format!("HTTP/1.1 {status}\r\n\r\n").as_bytes());
            let _ = socket.write_all(&data[..sent]);
            if sent == data.len() {
                let _ = socket.read(&mut [0; 1]);
            }
        }
    });
    let did = Arc::new(Mutex::new(Vec::new()));
    let session = open(address, &did, Vec::new());
    let mut news = Vec::new();
    wait("the pictures", || {
        news.extend(std::iter::from_fn(|| session.next()).map(|told| told.news));
        times(&did.lock().unwrap(), Kind::Video).len() >= 19
    });
    session.close().wait();
    let did = did.lock().unwrap();
    assert_eq!(times(&did, Kind::Video)[..6], [0, 80, 40, 20, 60, 160]);
    let mut pictures = times(&did, Kind::Video);
    pictures.sort_unstable();
    assert!(pictures.windows(2).all(|w| w[1] - w[0] == 20), "{pictures:?}");
    let sound = times(&did, Kind::Audio);
    assert!(sound.windows(2).all(|w| w[1] > w[0]), "{sound:?}");
    assert_eq!(did.iter().filter(|d| matches!(d, Did::Load(_))).count(), 1);
    let dropped = news.iter().filter(|n| matches!(n, News::Dropped(_))).count();
    let resumed = news.iter().filter(|n| matches!(n, News::Resumed(_))).count();
    assert_eq!((dropped, resumed), (1, 1), "{news:?}");
}

#[test]
fn a_decoder_starts_once_the_other_has_a_picture_or_has_gone() {
    let turns = Turns::default();
    let all: [_; 3] = std::array::from_fn(|_| Arc::new(Mutex::new(Vec::new())));
    let loaded = |which: usize| all[which].lock().unwrap().iter().any(|did| matches!(did, Did::Load(_)));
    let first = open_in_turn(serve("h264-720p-aac"), &all[0], Vec::new(), true, &turns);
    wait("the first", || loaded(0));
    let second = open_in_turn(serve("h264-720p-aac"), &all[1], Vec::new(), false, &turns);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!loaded(1));
    first.close();
    wait("the second", || loaded(1));
    // That has its picture, so there's no waiting for it to close.
    let third = open_in_turn(serve("h264-720p-aac"), &all[2], Vec::new(), false, &turns);
    wait("the third", || loaded(2));
    second.close();
    third.close();
}
