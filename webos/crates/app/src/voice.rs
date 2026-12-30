//! Plays a channel's sound without LG's player, for when there are two channels. The TV has one main output
//! for the sound of its players: the last to start takes it, and the other freezes, picture and all. So
//! those are given only the pictures, while the sounds are decoded here and go to the TV's mixer, in step
//! with the pictures.

use platform::avcodec::Decoder;
use platform::pulse::Sound;
use player::{Event, Fed};
use std::collections::VecDeque;
use std::ffi::CStr;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use stream::ts::Codec;

/// How much sound to take ahead of what's being played, in nanoseconds like all times here.
const AHEAD: i64 = 2_000_000_000;
/// How far the sound can drift from the picture before it's put right, and how far in one go. The first is
/// less than anyone notices.
const DRIFT: i64 = 25_000_000;
const JUMP: i64 = 200_000_000;
/// How much silence to play at a time.
const SILENCE: i64 = 20_000_000;
/// The picture has stopped if the player hasn't said its time for this long.
const STOPPED: Duration = Duration::from_millis(1000);
/// How many of the times the player says to go by, as each is a little early or late.
const STEADY: i64 = 16;
/// When to say how it's going, for the log.
const REPORT: Duration = Duration::from_secs(5);
/// How many times to say that the sound was moved, for the log.
const SAY: usize = 20;

/// Where the picture is, from the player saying so a few times a second.
#[derive(Default)]
struct Clock {
    /// When the picture's time was nought, going by what it has said. It's from `since`.
    zero: i64,
    since: Option<Instant>,
    count: i64,
    /// How many times it has said so.
    heard: u32,
    last: Option<(Instant, i64)>,
}

impl Clock {
    fn said(&mut self, time: i64, now: Instant) {
        let since = *self.since.get_or_insert(now);
        let zero = (now - since).as_nanos() as i64 - time;
        if self.count == 0 || (zero - self.zero).abs() > JUMP {
            (self.zero, self.count) = (zero, 1);
        } else {
            self.count = (self.count + 1).min(STEADY);
            self.zero += (zero - self.zero) / self.count;
        }
        self.heard += 1;
        self.last = Some((now, time));
    }

    /// How often it says so, usually.
    fn every(&self) -> Duration {
        let long = self.since.zip(self.last).map_or(Duration::ZERO, |(since, (last, _))| last - since);
        long / self.heard.saturating_sub(1).max(1)
    }

    fn at(&self, now: Instant) -> Option<i64> {
        let ((said, time), since) = (self.last?, self.since?);
        let stopped = now.saturating_duration_since(said) > STOPPED;
        Some(if stopped { time } else { (now - since).as_nanos() as i64 - self.zero })
    }
}

#[derive(Debug, PartialEq)]
enum Do {
    Play,
    /// Play this much silence first.
    Wait(i64),
    /// Leave this much out.
    Skip(i64),
}

/// Decides when the sound has to be moved to stay with the picture.
#[derive(Default)]
struct Step {
    settled: bool,
    drift: i64,
}

impl Step {
    /// `gap` is how much too early the next of the sound would be heard.
    fn next(&mut self, gap: i64) -> Do {
        if self.settled {
            self.drift += (gap - self.drift) / STEADY;
            self.settled = gap.abs() < JUMP && self.drift.abs() < DRIFT;
        }
        // Less than a millisecond is near enough.
        match gap / 1_000_000 {
            _ if self.settled => Do::Play,
            1.. => Do::Wait(gap),
            0 => {
                (self.settled, self.drift) = (true, 0);
                Do::Play
            }
            _ => Do::Skip(-gap),
        }
    }
}

#[derive(Default)]
struct Waiting {
    packets: VecDeque<(i64, Vec<u8>)>,
    clock: Clock,
    over: bool,
}

#[derive(Default)]
struct Shared {
    waiting: Mutex<Waiting>,
    more: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The next packet, once there is one. `None` when it's over.
    fn next(&self) -> Option<(i64, Vec<u8>)> {
        let empty = |waiting: &mut Waiting| waiting.packets.is_empty() && !waiting.over;
        let mut waiting = self.more.wait_while(self.lock(), empty).unwrap_or_else(|e| e.into_inner());
        if waiting.over { None } else { waiting.packets.pop_front() }
    }
}

/// Tells the sound where the picture is.
#[derive(Clone)]
pub struct Picture(Arc<Shared>);

impl Picture {
    pub fn at(&self, time: i64) {
        self.0.lock().clock.said(time, Instant::now());
    }
}

/// A channel's sound. It stops when this is dropped.
pub struct Voice(Arc<Shared>);

impl Voice {
    /// `rate` is what the stream says it is, and `volume` can change while it plays.
    pub fn start(codec: Codec, rate: u32, volume: Arc<AtomicU8>, events: Sender<Event>) -> Voice {
        let shared = Arc::new(Shared::default());
        let play = shared.clone();
        std::thread::spawn(move || {
            if let Err(why) = run(&play, codec, rate, &volume, &events) {
                let _ = events.send(Event::Said(format!("its sound can't be played: {why}")));
                // What's fed still has to go somewhere.
                while play.next().is_some() {}
            }
        });
        Voice(shared)
    }

    pub fn picture(&self) -> Picture {
        Picture(self.0.clone())
    }

    pub fn feed(&self, time: i64, data: &[u8]) -> Fed {
        let mut waiting = self.0.lock();
        if waiting.packets.front().is_some_and(|(first, _)| time - first > AHEAD) {
            return Fed::Full;
        }
        waiting.packets.push_back((time, data.to_vec()));
        self.0.more.notify_one();
        Fed::Taken
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        self.0.lock().over = true;
        self.0.more.notify_one();
    }
}

/// FFmpeg's name for it.
fn name(codec: Codec) -> &'static CStr {
    match codec {
        Codec::Aac => c"aac",
        Codec::Eac3 => c"eac3",
        // MPEG sound too, which has been made into it by now.
        _ => c"ac3",
    }
}

/// How many samples are in this long, and the other way round.
fn samples(time: i64, rate: u32) -> usize {
    (time * i64::from(rate) / 1_000_000_000) as usize
}

fn lasting(samples: usize, rate: u32) -> i64 {
    samples as i64 * 1_000_000_000 / i64::from(rate)
}

/// Left and right from however many speakers there are, in FFmpeg's order: left, right, centre, bass, then
/// those behind. As usual, the bass is left out and the rest are turned down to make room.
fn stereo(rows: &[&[f32]]) -> Vec<[f32; 2]> {
    const LESS: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let (centre, behind) = match rows.len() {
        0 => return Vec::new(),
        1 => return rows[0].iter().map(|&one| [one; 2]).collect(),
        3 => (Some(2), None),
        5 => (Some(2), Some(3)),
        6.. => (Some(2), Some(4)),
        _ => (None, None),
    };
    let room = 1.0 / (1.0 + centre.map_or(0.0, |_| LESS) + behind.map_or(0.0, |_| LESS));
    let mix = |i: usize, side: usize| {
        let centre = centre.map_or(0.0, |row| rows[row][i]);
        let behind = behind.map_or(0.0, |row| rows[row + side][i]);
        (rows[side][i] + LESS * (centre + behind)) * room
    };
    (0..rows[0].len()).map(|i| [mix(i, 0), mix(i, 1)]).collect()
}

fn run(shared: &Shared, codec: Codec, rate: u32, volume: &AtomicU8, events: &Sender<Event>) -> Result<(), String> {
    let mut decoder = Decoder::new(name(codec))?;
    let mut sound: Option<(u32, Sound)> = None;
    let mut step = Step::default();
    let mut report = Some(Instant::now() + REPORT);
    let (mut next, mut loud, mut moved, mut bad) = (0, 0.0, 0, 0);
    let say = |what: String| {
        let _ = events.send(Event::Said(what));
    };
    while let Some((time, data)) = shared.next() {
        let mut parts = Vec::new();
        if let Err(why) = decoder.decode(time, &data, |time, rows| parts.push((time, stereo(rows)))) {
            bad += 1;
            if bad <= 3 {
                say(why);
            }
        }
        for (time, mut part) in parts {
            // The fuller kind of AAC comes out at twice the rate that its frames say, and twice as long.
            let rate = if codec == Codec::Aac && part.len() == 2048 { rate * 2 } else { rate };
            if sound.as_ref().is_none_or(|(at, _)| *at != rate) {
                sound = Some((rate, Sound::open(c"Channel", rate)?));
                say(format!("its sound goes to the mixer, at {rate} a second"));
            }
            let Some((_, sound)) = &mut sound else { continue };
            let mut time = time.unwrap_or(next);
            next = time + lasting(part.len(), rate);
            loop {
                let now = {
                    let waiting = shared.lock();
                    if waiting.over {
                        return Ok(());
                    }
                    waiting.clock.at(Instant::now())
                };
                let Some(now) = now else {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                };
                let latency = sound.latency().as_nanos() as i64;
                if step.settled && report.take_if(|at| Instant::now() > *at).is_some() {
                    let (ahead, off) = (latency / 1_000_000, step.drift / 1_000_000);
                    let every = shared.lock().clock.every().as_millis();
                    say(format!(
                        "its sound is {off} ms early on average, with {ahead} ms in the mixer, and the picture's time comes every {every} ms"
                    ));
                }
                let was = step.settled;
                let what = step.next(time - now - latency);
                if was && !step.settled {
                    moved += 1;
                    if moved <= SAY {
                        let gap = (time - now - latency) / 1_000_000;
                        say(format!("its sound was {gap} ms early, {} ms on average", step.drift / 1_000_000));
                    }
                }
                match what {
                    Do::Play => break,
                    Do::Wait(gap) => sound.write(&vec![0; samples(gap.min(SILENCE), rate).max(1) * 2])?,
                    Do::Skip(gap) => {
                        let left_out = samples(gap, rate).clamp(1, part.len().max(1)).min(part.len());
                        part.drain(..left_out);
                        time += lasting(left_out, rate);
                        if part.is_empty() {
                            break;
                        }
                    }
                }
            }
            // A new volume is reached over the length of this, as going there at once makes a click.
            let wanted = f32::from(volume.load(Ordering::Relaxed)) / f32::from(crate::decoder::LOUDEST);
            let rise = (wanted - loud) / part.len().max(1) as f32;
            let out = part.iter().enumerate().flat_map(|(i, pair)| {
                let loud = loud + rise * i as f32;
                pair.map(|one| (one * loud * 32767.0).clamp(-32768.0, 32767.0) as i16)
            });
            sound.write(&out.collect::<Vec<_>>())?;
            loud = wanted;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use stream::ts::{Demuxer, Item};

    const MS: i64 = 1_000_000;

    #[test]
    fn the_clock_runs_between_what_the_player_says_and_stops_with_the_picture() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut clock = Clock::default();
        assert_eq!(clock.at(at(0)), None);
        for i in 0..40 {
            // Each is up to 15 ms late.
            clock.said(i * 200 * MS, at(i as u64 * 200 + (i as u64 * 7) % 16));
        }
        let now = clock.at(at(7900)).unwrap();
        assert!((now - 7892 * MS).abs() < 6 * MS, "{now}");
        assert_eq!(clock.at(at(20_000)), Some(7800 * MS));
        // It starts again from somewhere else.
        clock.said(8000 * MS, at(20_100));
        assert_eq!(clock.at(at(20_150)), Some(8050 * MS));
    }

    #[test]
    fn sound_is_moved_to_the_picture_and_then_left_alone() {
        let mut step = Step::default();
        assert_eq!(step.next(300 * MS), Do::Wait(300 * MS));
        assert_eq!(step.next(-40 * MS), Do::Skip(40 * MS));
        assert_eq!(step.next(MS / 2), Do::Play);
        // It's unsteady, but not off.
        for i in 0..200 {
            assert_eq!(step.next(if i % 2 == 0 { 20 * MS } else { -20 * MS }), Do::Play);
        }
        // It drifts.
        let drifted = (0..200).position(|i| step.next(i * MS / 2) != Do::Play).unwrap();
        assert!((50..100).contains(&drifted), "{drifted}");
        assert_eq!(step.next(0), Do::Play);
        assert_eq!(step.next(5000 * MS), Do::Wait(5000 * MS));
    }

    #[test]
    fn any_number_of_speakers_becomes_two() {
        let row = |level: f32| vec![level; 4];
        let rows: Vec<Vec<f32>> = [0.5, -0.5, 0.0, 1.0, 0.0, 0.0].map(row).into();
        let six: Vec<&[f32]> = rows.iter().map(Vec::as_slice).collect();
        let mixed = stereo(&six);
        assert_eq!(mixed.len(), 4);
        assert!(mixed[0][0] > 0.2 && mixed[0][0] == -mixed[0][1]);
        assert_eq!(stereo(&six[..2])[0], [0.5, -0.5]);
        assert_eq!(stereo(&six[..1])[0], [0.5, 0.5]);
        // All of them at once still fits.
        let loud = row(1.0);
        let most = stereo(&[loud.as_slice(); 6])[0][0];
        assert!((0.99..=1.001).contains(&most), "{most}");
    }

    /// Decodes a clip's sound: the time of each stretch, if it says, how many samples it has and the loudest.
    /// `None` if this computer has no FFmpeg.
    #[expect(clippy::type_complexity)]
    fn decoded(clip: &str, codec: Codec) -> Option<(Vec<(Option<i64>, usize)>, f32)> {
        let mut decoder = Decoder::new(name(codec)).map_err(|why| eprintln!("not tried: {why}")).ok()?;
        let data = std::fs::read(format!("../stream/tests/data/{clip}.ts")).unwrap();
        let (mut parts, mut loudest, mut pid) = (Vec::new(), 0f32, None);
        for item in Demuxer::default().feed(&data) {
            match item {
                Item::Tracks(tracks) => pid = tracks.iter().find(|track| track.codec == codec).map(|t| t.pid),
                Item::Packet(packet) if Some(packet.pid) == pid => {
                    let each = |time, rows: &[&[f32]]| {
                        let part = stereo(rows);
                        loudest = part.iter().flatten().fold(loudest, |most, one| most.max(one.abs()));
                        parts.push((time, part.len()));
                    };
                    decoder.decode(packet.pts.unwrap(), &packet.data, each).unwrap();
                }
                Item::Packet(_) => {}
            }
        }
        Some((parts, loudest))
    }

    #[test]
    fn each_kind_of_sound_is_decoded_with_its_times() {
        let clips = [
            ("h264-5s-aac", Codec::Aac, 48_000),
            ("mpeg2-576i-ac3", Codec::Ac3, 48_000),
            ("hevc-2160p-hdr10-eac3", Codec::Eac3, 48_000),
        ];
        for (clip, codec, rate) in clips {
            let Some((parts, loudest)) = decoded(clip, codec) else { return };
            assert!(parts.len() > 5 && loudest > 0.01, "{clip}: {} parts, {loudest}", parts.len());
            let (mut next, mut times) = (None::<i64>, 0);
            for (time, samples) in parts {
                if let (Some(time), Some(next)) = (time, next) {
                    assert!((time - next).abs() < 90, "{clip}: {time} rather than {next}");
                    times += 1;
                }
                next = Some(time.or(next).unwrap() + samples as i64 * 90_000 / rate);
            }
            assert!(times > 0, "{clip}");
        }
    }
}
