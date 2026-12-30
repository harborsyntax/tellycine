//! Plays one live stream: reads it on one thread and feeds a decoder on another, saying what each
//! step was and when. Changing channel closes one session and opens the next, which starts
//! connecting while the old one is still letting go of the TV's decoder.

mod reader;
pub mod sound;

use reader::Reader;
use sound::Mpeg;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use stream::audio::{self, Sound};
use stream::http::{Closer, Source};
use stream::ts::{Codec, Item, Packet, Track};
use stream::video::{self, Mastering, Picture};

const LOAD: Duration = Duration::from_secs(5);
/// What to wait for before starting without a stream's sound: this many pictures, and this much of the
/// stream. Some send a second at once, and others only as it happens, which is when the time matters.
const PICTURES_WITHOUT_SOUND: usize = 25;
const LENGTH_WITHOUT_SOUND: i64 = 3 * 90_000;
const WAIT_FOR_SOUND: Duration = Duration::from_millis(1500);
/// How long past the last picture's time to call it stopped.
const STALLED: Duration = Duration::from_millis(400);
/// How soon to log how it's going, and at most how long until the next time: each is twice the last.
const REPORT: Duration = Duration::from_secs(10);
const REPORT_MOST: Duration = Duration::from_secs(1200);
/// What it fails with for HLS, which has to be played another way.
pub const HLS: &str = "HLS streams can't be read yet";

/// What a stream is, for setting up a decoder.
#[derive(Clone, Debug, PartialEq)]
pub struct Format {
    pub video: Codec,
    pub picture: Picture,
    pub mastering: Option<Mastering>,
    /// MPEG sound is given to the decoder as plain 16-bit samples.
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
    /// The sound tracks it can play, and which of them it's playing.
    Sounds(Vec<Track>, Option<usize>),
    Format(Format),
    /// Its sound has come, after it was started without. Opening it again would play it.
    SoundCame,
    /// The decoder has been given its first data.
    Fed,
    /// The decoder says it's playing, which can be well before there's a picture.
    Playing,
    /// The first picture is on screen.
    Shown,
    /// The connection was lost, and why. What's been read carries on playing meanwhile.
    Dropped(String),
    /// It's connected again, this long after.
    Resumed(Duration),
    /// The picture has stopped, with nothing left to show.
    Stalled,
    /// It's moving again.
    Moving,
    Failed(String),
}

#[derive(Debug)]
pub struct Told {
    pub at: Instant,
    pub news: News,
}

/// How a stream's going so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stats {
    /// Bytes read, and packets of 188 of them that went missing on the way.
    pub read: usize,
    pub lost: usize,
    /// Pictures that reached the screen, and that were dropped to keep time.
    pub shown: usize,
    pub dropped: usize,
    /// How much has been read ahead of the picture on screen.
    pub ahead: Duration,
    /// Times the connection was lost.
    pub drops: usize,
}

/// The same, as it's added to.
#[derive(Clone, Default)]
pub(crate) struct Count(Arc<Mutex<Stats>>);

impl Count {
    pub fn change(&self, change: impl FnOnce(&mut Stats)) {
        change(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()));
    }
}

pub struct Session {
    closer: Closer,
    thread: Option<JoinHandle<()>>,
    news: Receiver<Told>,
    count: Count,
}

/// A session that's been told to stop, and may still be letting go of the decoder.
pub struct Closing(JoinHandle<()>);

impl Closing {
    pub fn wait(self) {
        let _ = self.0.join();
    }
}

impl Session {
    /// Starts a stream, with the sound track that `chosen` is the key of, if any is. `decoder` is made on
    /// the session's own thread. If `after` is still closing, connecting doesn't wait for it but decoding
    /// does.
    pub fn open(
        source: Source,
        chosen: Option<String>,
        decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String> + Send + 'static,
        after: Option<Closing>,
    ) -> Session {
        let count = Count::default();
        let counted = count.clone();
        let play = move |closer: &Closer, tell: &Tell| {
            run(source, chosen.as_deref(), decoder, after, &Around { closer, tell, count: &counted })
        };
        let mut session = Session::start(play);
        session.count = count;
        session
    }

    /// Plays some other way, on a thread of its own: `play` says the same things through `Tell`, and
    /// returns once it's told to close.
    pub fn start(play: impl FnOnce(&Closer, &Tell) -> Result<(), String> + Send + 'static) -> Session {
        let (sender, news) = channel();
        let closer = Closer::default();
        let tell = Tell(sender);
        let session = closer.clone();
        let thread = std::thread::spawn(move || {
            if let Err(why) = play(&session, &tell)
                && !session.is_closed()
            {
                tell.news(News::Failed(why));
            }
            session.close();
        });
        Session { closer, thread: Some(thread), news, count: Count::default() }
    }

    pub fn stats(&self) -> Stats {
        *self.count.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn next(&self) -> Option<Told> {
        self.news.try_recv().ok()
    }

    /// Drops the connection as if the provider had, for testing what happens then.
    pub fn cut(&self) {
        self.closer.cut();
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

/// Where a session says what's happened.
#[derive(Clone)]
pub struct Tell(Sender<Told>);

impl Tell {
    pub fn news(&self, news: News) {
        self.at(Instant::now(), news);
    }

    fn at(&self, at: Instant, news: News) {
        let _ = self.0.send(Told { at, news });
    }

    pub fn step(&self, step: impl Into<String>) {
        self.news(News::Step(step.into()));
    }
}

/// What a session's threads share.
struct Around<'a> {
    closer: &'a Closer,
    tell: &'a Tell,
    count: &'a Count,
}

/// What the reading thread hands over.
struct Waiting {
    items: Receiver<Result<Item, String>>,
    /// The bytes read and not yet decoded, wherever they're waiting. Reading pauses on this.
    bytes: Arc<AtomicUsize>,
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
    /// There are more bytes to be decoded, made here.
    fn made(&self, bytes: usize) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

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
    /// The sound track that it should be playing, if none of its sound has come.
    missing: Option<Track>,
    /// The time of the first picture, which everything's counted from.
    start: i64,
    packets: Vec<Packet>,
}

fn opening(waiting: &Waiting, chosen: Option<&str>, around: &Around) -> Result<Opening, String> {
    let Around { closer, tell, .. } = around;
    let mut video: Option<Track> = None;
    let mut audio: Option<Track> = None;
    let mut found: Option<(Picture, Option<Mastering>, i64)> = None;
    let mut heard = None;
    let mut packets = Vec::new();
    let mut pictures = 0;
    // When the first picture came, and the time of the last one so far.
    let (mut since, mut latest) = (Instant::now(), 0);
    let mut unknown = Unknown::default();
    loop {
        match waiting.next(Duration::from_millis(50), closer)? {
            None => {}
            Some(Item::Tracks(tracks)) => {
                let list: Vec<String> = tracks.iter().map(|t| format!("{:?}", t.codec)).collect();
                tell.step(format!("tracks: {}", list.join(", ")));
                video = Some(tracks.iter().find(|t| t.codec.is_video()).ok_or("there's no picture")?.clone());
                audio = sound::pick(&tracks, chosen).cloned();
                let sounds: Vec<Track> = tracks.iter().filter(|t| sound::can_play(t.codec)).cloned().collect();
                let playing = sounds.iter().position(|t| Some(t) == audio.as_ref());
                tell.news(News::Sounds(sounds, playing));
                if audio.is_none() && tracks.iter().any(|t| !t.codec.is_video()) {
                    tell.step("this sound can't be decoded yet, so it plays without");
                }
                (found, heard, pictures, unknown) = (None, None, 0, Unknown::default());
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
                        (since, latest) = (Instant::now(), pts);
                        tell.step("first complete picture");
                    }
                    if found.is_none() {
                        waiting.done(packet.data.len());
                        continue;
                    }
                    pictures += 1;
                    latest = packet.pts.unwrap_or(latest).max(latest);
                } else if is(&audio) {
                    if let (None, Some(track)) = (heard, &audio) {
                        heard = audio::describe(track.codec, &packet.data);
                        unknown.add(&packet.data);
                    }
                } else {
                    waiting.done(packet.data.len());
                    continue;
                }
                packets.push(packet);
            }
        }
        if let (Some((picture, mastering, start)), Some(video)) = (found, &video) {
            let quiet = pictures >= PICTURES_WITHOUT_SOUND
                && (latest - start >= LENGTH_WITHOUT_SOUND || since.elapsed() >= WAIT_FOR_SOUND);
            if heard.is_none() && audio.is_some() && !quiet {
                continue;
            }
            let missing = audio.clone().filter(|_| heard.is_none());
            if missing.is_some() {
                let length = (latest - start) / 90;
                tell.step(format!("no sound in the first {length} ms, so it starts without: {}", unknown.text()));
            }
            let audio = audio.zip(heard);
            let format = Format {
                video: video.codec,
                picture,
                mastering,
                audio: audio.as_ref().map(|(track, sound)| (track.codec, *sound)),
            };
            let audio = audio.map(|(track, _)| track.pid);
            return Ok(Opening { format, video: video.pid, audio, missing, start, packets });
        }
    }
}

/// Sound that couldn't be recognised, to say in the log what it was like.
#[derive(Default)]
struct Unknown {
    packets: usize,
    bytes: usize,
    first: Vec<u8>,
}

impl Unknown {
    fn add(&mut self, data: &[u8]) {
        if self.packets == 0 {
            self.first = data[..data.len().min(16)].to_vec();
        }
        self.packets += 1;
        self.bytes += data.len();
    }

    fn text(&self) -> String {
        if self.packets == 0 {
            return "none came".into();
        }
        let first: Vec<String> = self.first.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{} packets of {} bytes, starting {}", self.packets, self.bytes, first.join(" "))
    }
}

/// Packets for one of the decoder's inputs, with their times worked out.
#[derive(Default)]
struct Queue {
    packets: VecDeque<(i64, Vec<u8>)>,
    last: i64,
}

impl Queue {
    fn push(&mut self, time: Option<i64>, data: Vec<u8>, waiting: &Waiting) {
        // Without a time of its own, it goes with the one before.
        let time = time.unwrap_or(self.last);
        // From before the first picture: sound for nothing, or pictures that need an earlier one.
        if time >= 0 {
            self.last = time;
            self.packets.push_back((time, data));
        } else {
            waiting.done(data.len());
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
    source: Source,
    chosen: Option<&str>,
    decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String>,
    after: Option<Closing>,
    around: &Around,
) -> Result<(), String> {
    let Around { closer, tell, count } = *around;
    let (sender, items) = channel();
    let bytes = Arc::new(AtomicUsize::new(0));
    let waiting = Waiting { items, bytes: bytes.clone() };
    let (closer, count) = (closer.clone(), count.clone());
    let reader = Reader { source, closer, tell: tell.clone(), count, items: sender, waiting: bytes };
    std::thread::spawn(move || reader.run());

    if let Some(after) = after {
        after.wait();
        tell.step("old stream closed");
    }
    let mut decoder = decoder()?;
    let opening = opening(&waiting, chosen, around)?;
    tell.news(News::Format(opening.format.clone()));
    let result = play(&mut *decoder, opening, &waiting, around);
    decoder.unload();
    result
}

fn play(decoder: &mut dyn Decoder, opening: Opening, waiting: &Waiting, around: &Around) -> Result<(), String> {
    let Around { closer, tell, count } = *around;
    let (sender, events) = channel();
    decoder.load(&opening.format, sender)?;
    tell.step("decoder asked for");
    let (mut video, mut audio) = (Queue::default(), Queue::default());
    let mut mpeg = opening.format.audio.filter(|(codec, _)| *codec == Codec::MpegAudio).map(|(_, s)| Mpeg::new(s));
    let mut missing = opening.missing;
    let mut sort = |packet: Packet, video: &mut Queue, audio: &mut Queue| {
        let time = packet.pts.map(|pts| (pts - opening.start) * 100_000 / 9);
        if packet.pid == opening.video {
            video.push(time, packet.data, waiting);
        } else if Some(packet.pid) != opening.audio {
            if let Some(track) = missing.take_if(|track| track.pid == packet.pid) {
                match audio::describe(track.codec, &packet.data) {
                    Some(_) => tell.news(News::SoundCame),
                    None => missing = Some(track),
                }
            }
            waiting.done(packet.data.len());
        } else if let Some(mpeg) = &mut mpeg {
            for (time, samples) in mpeg.decode(time, &packet.data) {
                waiting.made(samples.len());
                audio.push(Some(time), samples, waiting);
            }
            waiting.done(packet.data.len());
        } else {
            audio.push(time, packet.data, waiting);
        }
    };
    for packet in opening.packets {
        sort(packet, &mut video, &mut audio);
    }
    let asked = Instant::now();
    let (mut loaded, mut shown, mut dropped, mut at) = (false, 0, 0, 0);
    // When the decoder last said the time, and the last picture's time if it's stopped there.
    let (mut said, mut stalled) = (Instant::now(), None);
    let (mut fed, mut started) = (false, false);
    let mut ended: Option<String> = None;
    let (mut reported, mut again) = (Instant::now(), REPORT);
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
                Event::Shown(more) => shown += more,
                Event::Dropped(more) => dropped += more,
                Event::At(time) => {
                    (at, said) = (time, Instant::now());
                    if stalled.is_some_and(|last| time > last) {
                        stalled = None;
                        tell.news(News::Moving);
                    }
                    // The decoder only says so a few times a second, so count back to the start.
                    if !std::mem::replace(&mut started, true) {
                        let since = Duration::from_nanos(time.max(0) as u64);
                        let now = Instant::now();
                        tell.at(now.checked_sub(since).unwrap_or(now), News::Shown);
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
            if busy && !std::mem::replace(&mut fed, true) {
                tell.news(News::Fed);
            }
        }
        let left = Duration::from_nanos((video.last - at).max(0) as u64);
        count.change(|stats| (stats.shown, stats.dropped, stats.ahead) = (shown, dropped, left));
        if started && stalled.is_none() && video.packets.is_empty() && said.elapsed() > left + STALLED {
            stalled = Some(video.last);
            tell.news(News::Stalled);
        }
        if reported.elapsed() > again {
            (reported, again) = (Instant::now(), (again * 2).min(REPORT_MOST));
            let ahead = (video.last - at) / 1_000_000;
            let held = waiting.bytes.load(Ordering::Relaxed) / 1024;
            let at = at / 1_000_000;
            tell.step(format!(
                "{shown} pictures shown, {dropped} dropped, at {at} ms, {ahead} ms read ahead, {held} KB waiting"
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
