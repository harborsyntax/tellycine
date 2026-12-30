//! Plays one live stream: reads it on one thread and feeds a decoder on another, saying what each
//! step was and when. Changing channel closes one session and opens the next, which starts
//! connecting while the old one is still letting go of the TV's decoder.

mod dolby;
mod reader;
pub mod sound;

use reader::Reader;
use sound::{Change, Listener};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use stream::audio::Sound;
use stream::http::{Closer, Source};
use stream::ts::{Codec, Item, Packet, Track};
use stream::video::{self, Mastering, Picture};

const LOAD: Duration = Duration::from_secs(5);
/// What to wait for before starting without a stream's sound: this many pictures, and this much of the
/// stream. Some send a second at once, and others only as it happens, which is when the time matters.
const PICTURES_WITHOUT_SOUND: usize = 25;
const LENGTH_WITHOUT_SOUND: i64 = 3 * 90_000;
const WAIT_FOR_SOUND: Duration = Duration::from_millis(1500);
/// How long a decoder that's been given enough has to start with sound it may not take.
const START: Duration = Duration::from_secs(3);
const ENOUGH_TO_START: i64 = 2_000_000_000;
/// Sound whose times are further than this from the picture's, in ticks of 1/90,000 of a second, isn't on
/// the same clock.
const ASTRAY: i64 = 10 * 90_000;
/// How many packets of sound to go by, and how far behind the picture they usually are: 90 to 190 ms on
/// the channels that were looked at.
const GAPS: usize = 10;
const USUAL: i64 = 150 * 90;
/// ffmpeg, which providers pass channels on with, waits this long for whichever of the picture and sound
/// has the later times when they're far apart, and sends the other on at once. That's each time it's passed
/// on, which the stream doesn't say: twice is what the one channel like this seems to be.
const HELD: i64 = 9950 * 90;
const PASSED_ON: i64 = 2;
/// How long to wait for a picture that such sound goes with.
const WAIT_FOR_ITS_SOUND: Duration = Duration::from_secs(4);
/// How long to go on changing sound before giving the decoder what there is.
const CHANGING: Duration = Duration::from_millis(5);
/// Sound from longer before the first picture than this isn't worth changing, in nanoseconds.
const EARLY: i64 = 500_000_000;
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
    /// MPEG sound is given to the decoder as plain 16-bit samples, and all AAC in its plain wrapper.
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
    /// The decoder has everything and won't start, which its kind of sound can do. Without, it would.
    SoundStuck,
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
    closing: Closing,
    news: Receiver<Told>,
    count: Count,
}

/// A session that's been told to stop, and may still be letting go of the decoder. Any number of others
/// can wait for that.
#[derive(Clone, Default)]
pub struct Closing(Arc<(Mutex<bool>, Condvar)>);

impl Closing {
    pub fn wait(&self) {
        let (over, changed) = &*self.0;
        let over = over.lock().unwrap_or_else(|e| e.into_inner());
        let _over = changed.wait_while(over, |over| !*over);
    }

    pub fn is_over(&self) -> bool {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Says that a session's over when its thread ends, however that is.
struct Over(Closing);

impl Drop for Over {
    fn drop(&mut self) {
        let (over, changed) = &*self.0.0;
        *over.lock().unwrap_or_else(|e| e.into_inner()) = true;
        changed.notify_all();
    }
}

/// Has decoders start one at a time. If one starts while another's still on its way to its first picture,
/// the TV can freeze that, and then never lets go of it.
#[derive(Clone, Default)]
pub struct Turns(Arc<Mutex<bool>>);

/// Others can start once this is dropped.
pub struct Turn(Turns);

/// How long to keep others waiting for a first picture.
pub const TURN: Duration = Duration::from_secs(5);

impl Turns {
    /// Waits for a turn. `None` if it's closed first.
    pub fn take(&self, closer: &Closer) -> Option<Turn> {
        while !closer.is_closed() {
            if !std::mem::replace(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()), true) {
                return Some(Turn(self.clone()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
}

impl Session {
    /// Starts a stream, with the sound that's wanted. `decoder` is made on the session's own thread. If
    /// any of `after` are still closing, connecting doesn't wait for them but decoding does.
    pub fn open(
        source: Source,
        wanted: Wanted,
        decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String> + Send + 'static,
        after: Vec<Closing>,
        turns: Turns,
    ) -> Session {
        let count = Count::default();
        let counted = count.clone();
        let play = move |closer: &Closer, tell: &Tell| {
            run(source, &wanted, decoder, after, &turns, &Around { closer, tell, count: &counted })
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
        let closing = Closing::default();
        let over = Over(closing.clone());
        std::thread::spawn(move || {
            let _over = over;
            if let Err(why) = play(&session, &tell)
                && !session.is_closed()
            {
                tell.news(News::Failed(why));
            }
            session.close();
        });
        Session { closer, closing, news, count: Count::default() }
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
    pub fn close(self) -> Closing {
        self.closer.close();
        self.closing.clone()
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

/// Which sound to play.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Wanted {
    #[default]
    Usual,
    /// The track with this key, or the most like it.
    Like(String),
    Nothing,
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
    /// What to add to its sound's times, in ticks of 1/90,000 of a second.
    apart: i64,
    /// What its sound has to go through first, for the decoder.
    change: Option<Change>,
    /// The sound track that it should be playing, if none has come that's known.
    missing: Option<(u16, Listener)>,
    /// The time of the first picture, which everything's counted from.
    start: i64,
    packets: Vec<Packet>,
}

fn opening(waiting: &Waiting, wanted: &Wanted, around: &Around) -> Result<Opening, String> {
    let Around { closer, tell, .. } = around;
    let mut video: Option<Track> = None;
    let mut audio: Option<(Track, Listener)> = None;
    let mut found: Option<(Picture, Option<Mastering>, i64)> = None;
    let mut heard = None;
    let mut packets = Vec::new();
    let mut pictures = 0;
    // The times of the first and last packets of sound, and how far each has been behind the latest picture.
    let (mut sound_at, mut gaps) = (None::<(i64, i64)>, Vec::<i64>::new());
    // Where the last complete picture is in what's come, and its time, if the sound's nowhere near.
    let mut complete: Option<(usize, i64)> = None;
    // When the first picture came, and the time of the last one so far.
    let (mut since, mut latest) = (Instant::now(), 0);
    loop {
        match waiting.next(Duration::from_millis(50), closer)? {
            None => {}
            Some(Item::Tracks(tracks)) => {
                let list: Vec<String> = tracks.iter().map(|t| format!("{:?}", t.codec)).collect();
                tell.step(format!("tracks: {}", list.join(", ")));
                video = Some(tracks.iter().find(|t| t.codec.is_video()).ok_or("there's no picture")?.clone());
                let sounds: Vec<Track> = tracks.iter().filter(|t| !t.codec.is_video()).cloned().collect();
                let picked = match wanted {
                    Wanted::Usual => sound::pick(&tracks, None),
                    Wanted::Like(key) => sound::pick(&tracks, Some(key)),
                    Wanted::Nothing => None,
                };
                let playing = sounds.iter().position(|t| Some(t) == picked);
                audio = picked.map(|track| (track.clone(), Listener::new(track.codec)));
                tell.news(News::Sounds(sounds, playing));
                (found, heard, pictures) = (None, None, 0);
                (sound_at, gaps, complete) = (None, Vec::new(), None);
                waiting.done(packets.drain(..).map(|p: Packet| p.data.len()).sum());
            }
            Some(Item::Packet(packet)) => {
                if video.as_ref().is_some_and(|t| t.pid == packet.pid) {
                    if found.is_none()
                        && let (Some(pts), Some(track)) = (packet.pts, &mut video)
                        && let Some(picture) = video::start(track.codec, &packet.data)
                    {
                        found = Some((picture, video::mastering(&packet.data), pts));
                        (since, latest) = (Instant::now(), pts);
                        tell.step("first complete picture");
                        let codec = video::really(track.codec, &packet.data);
                        if codec != track.codec {
                            tell.step(format!("its picture is really {codec:?}"));
                            track.codec = codec;
                        }
                    }
                    if found.is_none() {
                        waiting.done(packet.data.len());
                        continue;
                    }
                    pictures += 1;
                    latest = packet.pts.unwrap_or(latest).max(latest);
                    if let (Some(pts), Some((_, at)), Some(track)) = (packet.pts, sound_at, &video)
                        && (latest - at).abs() > ASTRAY
                        && video::start(track.codec, &packet.data).is_some()
                    {
                        complete = Some((packets.len(), pts));
                    }
                } else if let Some((track, listener)) = audio.as_mut().filter(|(t, _)| t.pid == packet.pid) {
                    sound_at = packet.pts.map(|pts| (sound_at.map_or(pts, |(first, _)| first), pts)).or(sound_at);
                    gaps.extend(packet.pts.filter(|_| found.is_some()).map(|pts| latest - pts));
                    if heard.is_none() {
                        heard = listener.hear(&packet.data);
                        if let Some((codec, _)) = heard.filter(|(codec, _)| *codec != track.codec) {
                            tell.step(format!("its sound is really {codec:?}"));
                        }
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
            // Sound that's nowhere near is on a clock of its own, so it goes by what it's sent with.
            let (mut start, mut apart) = (start, 0);
            if let Some((first, last)) = sound_at.filter(|(_, at)| heard.is_some() && (latest - at).abs() > ASTRAY) {
                // The middle one, as a few can be far from the rest.
                gaps.sort_unstable();
                let gap = gaps.get(gaps.len() / 2).copied().unwrap_or(latest - last);
                // What was sent before the sound that goes with it has none, so it's left out.
                let line_up = |times: i64| {
                    let apart = gap + HELD * times * gap.signum() - USUAL;
                    let from = complete.filter(|(_, pts)| start < first + apart && *pts >= first + apart);
                    (from.is_some() || start >= first + apart).then_some((apart, from))
                };
                let lined_up = line_up(PASSED_ON).filter(|_| gaps.len() >= GAPS);
                if lined_up.is_none() && since.elapsed() < WAIT_FOR_ITS_SOUND {
                    continue;
                }
                // If there isn't enough for that yet, sound at the wrong time is better than none.
                let less = || (0..PASSED_ON).rev().find_map(line_up);
                let from;
                (apart, from) = lined_up.or_else(less).unwrap_or((gap - USUAL, None));
                if let Some((from, pts)) = from {
                    let mut at = 0;
                    packets.retain(|packet: &Packet| {
                        at += 1;
                        let keep = at > from || packet.pid != video.pid;
                        if !keep {
                            waiting.done(packet.data.len());
                        }
                        keep
                    });
                    start = pts;
                }
                tell.step(format!(
                    "its sound's times aren't the picture's, so they're moved {} ms, by {} packets",
                    apart / 90,
                    gaps.len()
                ));
            }
            let pid = audio.as_ref().map(|(track, _)| track.pid).filter(|_| heard.is_some());
            let missing = audio.map(|(track, listener)| (track.pid, listener)).filter(|_| heard.is_none());
            if let Some((_, listener)) = &missing {
                let length = (latest - start) / 90;
                tell.step(format!("no sound in the first {length} ms, so it starts without: {}", listener.text()));
            }
            let format = Format {
                video: video.codec,
                picture,
                mastering,
                audio: heard.map(|(codec, sound)| (if codec == Codec::AacLatm { Codec::Aac } else { codec }, sound)),
            };
            let change = heard.and_then(|(codec, sound)| Change::of(codec, sound));
            return Ok(Opening { format, video: video.pid, audio: pid, apart, change, missing, start, packets });
        }
    }
}

/// Packets for one of the decoder's inputs, with their times worked out.
#[derive(Default)]
struct Queue {
    packets: VecDeque<(i64, Vec<u8>)>,
    last: i64,
    /// What sound has to go through first, and what's still to. That takes time, so it's only done as the
    /// decoder needs it.
    change: Option<Change>,
    unchanged: VecDeque<(Option<i64>, Vec<u8>)>,
}

impl Queue {
    fn push(&mut self, time: Option<i64>, data: Vec<u8>, waiting: &Waiting) {
        if self.change.is_some() && time.is_none_or(|time| time > -EARLY) {
            self.unchanged.push_back((time, data));
        } else {
            self.add(time, data, waiting);
        }
    }

    fn is_empty(&self) -> bool {
        self.packets.is_empty() && self.unchanged.is_empty()
    }

    /// Changes some of what has to be, if there's nothing else to feed.
    fn change(&mut self, waiting: &Waiting) {
        let since = Instant::now();
        while self.packets.is_empty() && since.elapsed() < CHANGING {
            let (Some(change), Some((time, data))) = (&mut self.change, self.unchanged.pop_front()) else { return };
            for (time, changed) in change.take(time, &data) {
                waiting.made(changed.len());
                self.add(Some(time), changed, waiting);
            }
            waiting.done(data.len());
        }
    }

    fn add(&mut self, time: Option<i64>, data: Vec<u8>, waiting: &Waiting) {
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
        self.change(waiting);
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
    wanted: &Wanted,
    decoder: impl FnOnce() -> Result<Box<dyn Decoder>, String>,
    after: Vec<Closing>,
    turns: &Turns,
    around: &Around,
) -> Result<(), String> {
    let Around { closer, tell, count } = *around;
    let (sender, items) = channel();
    let bytes = Arc::new(AtomicUsize::new(0));
    let waiting = Waiting { items, bytes: bytes.clone() };
    let (closer, count) = (closer.clone(), count.clone());
    let reader = Reader { source, closer, tell: tell.clone(), count, items: sender, waiting: bytes };
    std::thread::spawn(move || reader.run());

    if !after.is_empty() {
        after.iter().for_each(Closing::wait);
        tell.step("old stream closed");
    }
    let mut decoder = decoder()?;
    let opening = opening(&waiting, wanted, around)?;
    tell.news(News::Format(opening.format.clone()));
    let Some(turn) = turns.take(around.closer) else { return Ok(()) };
    let result = play(&mut *decoder, opening, &waiting, turn, around);
    decoder.unload();
    result
}

fn play(
    decoder: &mut dyn Decoder,
    opening: Opening,
    waiting: &Waiting,
    turn: Turn,
    around: &Around,
) -> Result<(), String> {
    let Around { closer, tell, count } = *around;
    let (sender, events) = channel();
    decoder.load(&opening.format, sender)?;
    tell.step("decoder asked for");
    let mut video = Queue::default();
    let mut audio = Queue { change: opening.change, ..Queue::default() };
    let mut missing = opening.missing;
    // The one kind that's changed on the way, so the one that isn't sure to work.
    let mut doubtful = opening.format.audio.is_some_and(|(codec, _)| codec == Codec::MpegAudio);
    let mut first_fed: Option<Instant> = None;
    // How far the first of the sound is from the pictures it's sent with, for the log.
    let mut gaps = Vec::new();
    let mut sort = |packet: Packet, video: &mut Queue, audio: &mut Queue| {
        let apart = if Some(packet.pid) == opening.audio { opening.apart } else { 0 };
        let time = packet.pts.map(|pts| (pts + apart - opening.start) * 100_000 / 9);
        if let Some(time) = time.filter(|_| Some(packet.pid) == opening.audio && gaps.len() < GAPS) {
            gaps.push((time - video.last) / 1_000_000);
            if gaps.len() == GAPS {
                let (first, average) = (gaps[0], gaps.iter().sum::<i64>() / GAPS as i64);
                tell.step(format!("sound is sent {average} ms from the picture, {first} ms at first"));
            }
        }
        if packet.pid == opening.video {
            video.push(time, packet.data, waiting);
        } else if Some(packet.pid) != opening.audio {
            let known = missing.as_mut().filter(|(pid, _)| *pid == packet.pid).and_then(|(_, l)| l.hear(&packet.data));
            if known.is_some() {
                missing = None;
                tell.news(News::SoundCame);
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
    let mut started = false;
    let mut turn = Some(turn);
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
        if started || asked.elapsed() > TURN {
            drop(turn.take());
        }
        if !loaded && asked.elapsed() > LOAD {
            return Err("the TV's decoder didn't get ready".into());
        }
        let mut busy = false;
        if loaded {
            busy = video.feed(Kind::Video, decoder, waiting, tell) | audio.feed(Kind::Audio, decoder, waiting, tell);
            if busy && first_fed.is_none() {
                first_fed = Some(Instant::now());
                tell.news(News::Fed);
            }
        }
        let waited = first_fed.is_some_and(|since| since.elapsed() > START);
        if doubtful && !started && waited && video.last > ENOUGH_TO_START {
            doubtful = false;
            tell.news(News::SoundStuck);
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
            if video.is_empty() && audio.is_empty() {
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
