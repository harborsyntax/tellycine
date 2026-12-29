//! Plays one live stream: reads it on one thread and feeds a decoder on another, saying what each
//! step was and when. Changing channel closes one session and opens the next, which starts
//! connecting while the old one is still letting go of the TV's decoder.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use stream::audio::{self, Sound};
use stream::http::{self, Closer};
use stream::ts::{Codec, Demuxer, Item, Packet, Track};
use stream::video::{self, Mastering, Picture};

/// How much of a stream may wait to be decoded before reading pauses.
const MOST_WAITING: usize = 24 * 1024 * 1024;
const LOAD: Duration = Duration::from_secs(5);
/// Pictures to wait for before deciding a stream's sound isn't coming.
const PICTURES_WITHOUT_SOUND: usize = 25;
const REPORT: Duration = Duration::from_secs(2);

/// What a stream is, for setting up a decoder.
#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub video: Codec,
    pub picture: Picture,
    pub mastering: Option<Mastering>,
    pub audio: Option<(Codec, Sound)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

#[derive(Debug, PartialEq)]
pub enum Fed {
    Taken,
    /// No room: offer the same again shortly.
    Full,
    Refused(String),
}

/// What a decoder says, from any thread.
#[derive(Debug)]
pub enum Event {
    Loaded,
    Playing,
    /// This many more pictures have reached the screen.
    Shown(usize),
    /// This many were thrown away to keep time.
    Dropped(usize),
    /// The time of the picture on screen, now and then.
    At(i64),
    Failed(String),
    /// Anything else, for the log.
    Said(String),
}

/// The TV's decoder. Times are in nanoseconds from the stream's first picture.
pub trait Decoder: Send {
    fn load(&mut self, format: &Format, events: Sender<Event>) -> Result<(), String>;
    fn play(&mut self);
    fn feed(&mut self, kind: Kind, time: i64, data: &[u8]) -> Fed;
    /// Lets go of the TV's decoder, before returning.
    fn unload(&mut self);
}

#[derive(Debug)]
pub enum News {
    Step(String),
    Format(Format),
    /// The decoder has been given its first data.
    Fed,
    /// The decoder says it's playing, which can be well before there's a picture.
    Playing,
    /// The first picture is on screen.
    Shown,
    Failed(String),
}

#[derive(Debug)]
pub struct Told {
    pub at: Instant,
    pub news: News,
}

pub struct Session {
    closer: Closer,
    thread: Option<JoinHandle<()>>,
    news: Receiver<Told>,
}

/// A session that's been told to stop, and may still be letting go of the decoder.
pub struct Closing(JoinHandle<()>);

impl Closing {
    pub fn wait(self) {
        let _ = self.0.join();
    }
}

impl Session {
    /// Starts a stream. `decoder` is made on the session's own thread. If `after` is still closing,
    /// connecting doesn't wait for it but decoding does.
    pub fn open(
        address: String,
        decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String> + Send + 'static,
        after: Option<Closing>,
    ) -> Session {
        let (sender, news) = channel();
        let closer = Closer::default();
        let tell = Tell(sender);
        let session = closer.clone();
        let thread = std::thread::spawn(move || {
            if let Err(why) = run(address, decoder, after, &session, &tell)
                && !session.is_closed()
            {
                tell.news(News::Failed(why));
            }
            session.close();
        });
        Session { closer, thread: Some(thread), news }
    }

    pub fn next(&self) -> Option<Told> {
        self.news.try_recv().ok()
    }

    /// Hangs up at once. The decoder follows on the session's own thread.
    pub fn close(mut self) -> Closing {
        self.closer.close();
        Closing(self.thread.take().expect("a session is closed once"))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.closer.close();
    }
}

#[derive(Clone)]
struct Tell(Sender<Told>);

impl Tell {
    fn news(&self, news: News) {
        self.at(Instant::now(), news);
    }

    fn at(&self, at: Instant, news: News) {
        let _ = self.0.send(Told { at, news });
    }

    fn step(&self, step: impl Into<String>) {
        self.news(News::Step(step.into()));
    }
}

/// What the reading thread hands over.
struct Waiting {
    items: Receiver<Result<Item, String>>,
    /// The bytes read and not yet decoded, wherever they're waiting. Reading pauses on this.
    bytes: Arc<AtomicUsize>,
}

fn size(item: &Item) -> usize {
    if let Item::Packet(p) = item { p.data.len() } else { 0 }
}

fn read(address: &str, closer: &Closer, tell: &Tell, items: &Sender<Result<Item, String>>, bytes: &AtomicUsize) {
    let read = || -> Result<(), String> {
        let started = Instant::now();
        let mut stream = http::open(address, closer)?;
        for (step, after) in &stream.steps {
            tell.at(started + *after, News::Step((*step).into()));
        }
        let mut demuxer = Demuxer::default();
        let mut buffer = vec![0; 64 * 1024];
        let mut first = true;
        loop {
            let got = stream.read(&mut buffer)?;
            if got == 0 {
                return Err("the stream ended".into());
            }
            if std::mem::take(&mut first) {
                tell.step(format!("first data, {}", if stream.kind.is_empty() { "no type" } else { &stream.kind }));
                if buffer[..got].starts_with(b"#EXTM3U") {
                    return Err("HLS streams can't be read yet".into());
                }
            }
            for item in demuxer.feed(&buffer[..got]) {
                bytes.fetch_add(size(&item), Ordering::Relaxed);
                if items.send(Ok(item)).is_err() {
                    return Ok(());
                }
            }
            while bytes.load(Ordering::Relaxed) > MOST_WAITING && !closer.is_closed() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    };
    if let Err(why) = read() {
        let _ = items.send(Err(why));
    }
}

impl Waiting {
    fn next(&self, wait: Duration, closer: &Closer) -> Result<Option<Item>, String> {
        if closer.is_closed() {
            return Err("closed".into());
        }
        match self.items.recv_timeout(wait) {
            Ok(Ok(item)) => Ok(Some(item)),
            Ok(Err(why)) => Err(why),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("reading stopped".into()),
        }
    }
}

impl Waiting {
    /// These bytes have been decoded, or weren't needed.
    fn done(&self, bytes: usize) {
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }
}

/// The start of a stream, once there's enough of it to set up a decoder.
struct Opening {
    format: Format,
    video: u16,
    audio: Option<u16>,
    /// The time of the first picture, which everything's counted from.
    start: i64,
    packets: Vec<Packet>,
}

fn can_play(codec: Codec) -> bool {
    matches!(codec, Codec::Aac | Codec::Ac3 | Codec::Eac3)
}

fn opening(waiting: &Waiting, closer: &Closer, tell: &Tell) -> Result<Opening, String> {
    let mut video: Option<Track> = None;
    let mut audio: Option<Track> = None;
    let mut found: Option<(Picture, Option<Mastering>, i64)> = None;
    let mut sound = None;
    let mut packets = Vec::new();
    let mut pictures = 0;
    loop {
        match waiting.next(Duration::from_millis(50), closer)? {
            None => {}
            Some(Item::Tracks(tracks)) => {
                let list: Vec<String> = tracks.iter().map(|t| format!("{:?}", t.codec)).collect();
                tell.step(format!("tracks: {}", list.join(", ")));
                video = Some(tracks.iter().find(|t| t.codec.is_video()).ok_or("there's no picture")?.clone());
                audio = tracks.iter().find(|t| can_play(t.codec)).cloned();
                if audio.is_none() && tracks.iter().any(|t| !t.codec.is_video()) {
                    tell.step("this sound can't be decoded yet, so it plays without");
                }
                (found, sound, pictures) = (None, None, 0);
                waiting.done(packets.drain(..).map(|p: Packet| p.data.len()).sum());
            }
            Some(Item::Packet(packet)) => {
                let is = |track: &Option<Track>| track.as_ref().is_some_and(|t| t.pid == packet.pid);
                if is(&video) {
                    if found.is_none()
                        && let (Some(pts), Some(track)) = (packet.pts, &video)
                        && let Some(picture) = video::start(track.codec, &packet.data)
                    {
                        found = Some((picture, video::mastering(&packet.data), pts));
                        tell.step("first complete picture");
                    }
                    if found.is_none() {
                        waiting.done(packet.data.len());
                        continue;
                    }
                    pictures += 1;
                } else if is(&audio) {
                    if let (None, Some(track)) = (sound, &audio) {
                        sound = audio::describe(track.codec, &packet.data);
                    }
                } else {
                    waiting.done(packet.data.len());
                    continue;
                }
                packets.push(packet);
            }
        }
        let quiet = pictures >= PICTURES_WITHOUT_SOUND;
        if let (Some((picture, mastering, start)), Some(video)) = (found, &video)
            && (sound.is_some() || audio.is_none() || quiet)
        {
            let audio = audio.zip(sound);
            let format = Format {
                video: video.codec,
                picture,
                mastering,
                audio: audio.as_ref().map(|(track, sound)| (track.codec, *sound)),
            };
            return Ok(Opening { format, video: video.pid, audio: audio.map(|(t, _)| t.pid), start, packets });
        }
    }
}

/// Packets for one of the decoder's inputs, with their times worked out.
#[derive(Default)]
struct Queue {
    packets: VecDeque<(i64, Vec<u8>)>,
    last: i64,
}

impl Queue {
    fn push(&mut self, packet: Packet, start: i64, waiting: &Waiting) {
        // Without a time of its own, it goes with the one before.
        let time = packet.pts.map_or(self.last, |pts| (pts - start) * 100_000 / 9);
        // From before the first picture: sound for nothing, or pictures that need an earlier one.
        if time >= 0 {
            self.last = time;
            self.packets.push_back((time, packet.data));
        } else {
            waiting.done(packet.data.len());
        }
    }

    /// Feeds until the decoder is full. True if it took anything.
    fn feed(&mut self, kind: Kind, decoder: &mut dyn Decoder, waiting: &Waiting, tell: &Tell) -> bool {
        let mut any = false;
        while let Some((time, data)) = self.packets.front() {
            match decoder.feed(kind, *time, data) {
                Fed::Full => return any,
                Fed::Taken => {}
                Fed::Refused(why) => tell.step(format!("{kind:?} refused: {why}")),
            }
            any = true;
            waiting.done(data.len());
            self.packets.pop_front();
        }
        any
    }
}

fn run(
    address: String,
    decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String>,
    after: Option<Closing>,
    closer: &Closer,
    tell: &Tell,
) -> Result<(), String> {
    let (sender, items) = channel();
    let bytes = Arc::new(AtomicUsize::new(0));
    let waiting = Waiting { items, bytes: bytes.clone() };
    let reader = (closer.clone(), tell.clone());
    std::thread::spawn(move || read(&address, &reader.0, &reader.1, &sender, &bytes));

    if let Some(after) = after {
        after.wait();
        tell.step("old stream closed");
    }
    let mut decoder = decoder()?;
    let opening = opening(&waiting, closer, tell)?;
    tell.news(News::Format(opening.format.clone()));
    let result = play(&mut *decoder, opening, &waiting, closer, tell);
    decoder.unload();
    result
}

fn play(
    decoder: &mut dyn Decoder,
    opening: Opening,
    waiting: &Waiting,
    closer: &Closer,
    tell: &Tell,
) -> Result<(), String> {
    let (sender, events) = channel();
    decoder.load(&opening.format, sender)?;
    tell.step("decoder asked for");
    let (mut video, mut audio) = (Queue::default(), Queue::default());
    let sort = |packet: Packet, video: &mut Queue, audio: &mut Queue| {
        if packet.pid == opening.video {
            video.push(packet, opening.start, waiting);
        } else if Some(packet.pid) == opening.audio {
            audio.push(packet, opening.start, waiting);
        } else {
            waiting.done(packet.data.len());
        }
    };
    for packet in opening.packets {
        sort(packet, &mut video, &mut audio);
    }
    let asked = Instant::now();
    let (mut loaded, mut shown, mut dropped, mut at) = (false, 0, 0, 0);
    let mut fed: Option<Instant> = None;
    // How long after the first data the first picture's time came round. The decoder gives the time
    // a few times a second, always a little late, so the earliest answer is the closest.
    let mut moving = i64::MAX;
    let mut ended: Option<String> = None;
    let mut reported = Instant::now();
    loop {
        if closer.is_closed() {
            return Ok(());
        }
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Loaded => {
                    tell.step("decoder ready");
                    loaded = true;
                    decoder.play();
                }
                Event::Playing => tell.news(News::Playing),
                Event::Shown(more) => {
                    if shown == 0 {
                        tell.news(News::Shown);
                    }
                    shown += more;
                }
                Event::Dropped(more) => dropped += more,
                Event::At(time) => {
                    at = time;
                    if let Some(fed) = fed {
                        moving = moving.min(fed.elapsed().as_millis() as i64 - time / 1_000_000);
                    }
                }
                Event::Failed(why) => return Err(why),
                Event::Said(what) => tell.step(what),
            }
        }
        if !loaded && asked.elapsed() > LOAD {
            return Err("the TV's decoder didn't get ready".into());
        }
        let mut busy = false;
        if loaded {
            busy = video.feed(Kind::Video, decoder, waiting, tell) | audio.feed(Kind::Audio, decoder, waiting, tell);
            if busy && fed.is_none() {
                fed = Some(Instant::now());
                tell.news(News::Fed);
            }
        }
        if reported.elapsed() > REPORT {
            reported = Instant::now();
            let ahead = (video.last - at) / 1_000_000;
            let held = waiting.bytes.load(Ordering::Relaxed) / 1024;
            let at = at / 1_000_000;
            tell.step(format!(
                "{shown} pictures shown, {dropped} dropped, moving {moving} ms after the first data, at {at} ms, {ahead} ms read ahead, {held} KB waiting"
            ));
        }
        if ended.is_some() {
            std::thread::sleep(Duration::from_millis(5));
            if video.packets.is_empty() && audio.packets.is_empty() {
                return Err(ended.unwrap_or_default());
            }
            continue;
        }
        // Whatever's arrived, waiting for more only if the decoder has nothing to do.
        let mut wait = Duration::from_millis(if busy { 0 } else { 4 });
        loop {
            match waiting.next(wait, closer) {
                Ok(Some(Item::Packet(packet))) => sort(packet, &mut video, &mut audio),
                Ok(Some(Item::Tracks(_))) => return Err("the channel changed what it sends".into()),
                Ok(None) => break,
                Err(why) => {
                    ended = Some(why);
                    break;
                }
            }
            wait = Duration::ZERO;
        }
    }
}
