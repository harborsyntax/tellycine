//! Reads a live stream and keeps it going: when the server hangs up it connects again and carries on
//! from the picture it had reached, so what's waiting to be shown can hide the gap.

use crate::{Count, HLS, News, Tell};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use stream::http::{self, Closer, Source};
use stream::ts::{Codec, Demuxer, Item, Packet, Track};
use stream::video;

/// How much of a stream may wait to be decoded before reading pauses.
const MOST_WAITING: usize = 24 * 1024 * 1024;
/// The waits before connecting again, the last of them repeated until giving up.
const WAITS: [Duration; 4] =
    [Duration::ZERO, Duration::from_millis(500), Duration::from_secs(1), Duration::from_secs(2)];
const GIVE_UP: Duration = Duration::from_secs(60);

const SECOND: i64 = 90_000;
/// How far a reconnected stream's times may be from where it was and still be the same stream.
const BEHIND: i64 = 180 * SECOND;
const AHEAD: i64 = 60 * SECOND;
/// A jump in a stream's times bigger than this is its clock starting again, not a gap.
const JUMP: i64 = 10 * SECOND;
/// About one picture, to leave between the last before a jump and the first after.
const PICTURE: i64 = SECOND / 25;
/// How long to look for it. What a server sends again comes at once, so if that isn't enough it isn't
/// coming: some start a short film again instead, for a channel that's off the air.
const LOOKING: Duration = Duration::from_secs(3);
/// How far past the picture it was at to look for it before starting from the next complete one.
const MISSED: i64 = 2 * SECOND;

pub(crate) struct Reader {
    pub source: Source,
    pub closer: Closer,
    pub tell: Tell,
    pub count: Count,
    pub items: Sender<Result<Item, String>>,
    /// The bytes read and not yet decoded.
    pub waiting: Arc<AtomicUsize>,
}

/// Why a connection ended.
enum End {
    /// Nobody's listening any more.
    Finished,
    /// Connecting again may help.
    Dropped(String),
    /// It holds something else now, so the decoder has to be set up again.
    Changed,
}

/// Where the stream had got to.
#[derive(Default)]
struct Progress {
    demuxer: Demuxer,
    tracks: Vec<Track>,
    clock: Clock,
    dropped: Option<Instant>,
    /// The last connection brought data and nothing new, so there's no use looking in the next.
    fruitless: bool,
}

impl Reader {
    pub fn run(self) {
        let mut progress = Progress::default();
        let mut tries = 0;
        loop {
            let why = match self.connection(&mut progress) {
                End::Finished => return,
                End::Changed => "the channel changed what it sends".into(),
                // It never got going, so there's nothing to carry on from.
                End::Dropped(why) if progress.clock.last.is_empty() => why,
                End::Dropped(why) => {
                    let since = *progress.dropped.get_or_insert_with(|| {
                        tries = 0;
                        self.tell.news(News::Dropped(why.clone()));
                        self.count.change(|stats| stats.drops += 1);
                        Instant::now()
                    });
                    let wait = WAITS[tries.min(WAITS.len() - 1)];
                    tries += 1;
                    if since.elapsed() + wait < GIVE_UP {
                        if !self.sleep(wait) {
                            return;
                        }
                        continue;
                    }
                    why
                }
            };
            let _ = self.items.send(Err(why));
            return;
        }
    }

    /// False if it's been closed meanwhile.
    fn sleep(&self, wait: Duration) -> bool {
        let until = Instant::now() + wait;
        while Instant::now() < until && !self.closer.is_closed() {
            std::thread::sleep(Duration::from_millis(20).min(wait));
        }
        !self.closer.is_closed()
    }

    fn connection(&self, progress: &mut Progress) -> End {
        let started = Instant::now();
        let again = !progress.clock.last.is_empty();
        let mut stream = match http::open(&self.source, &self.closer) {
            Ok(stream) => stream,
            Err(why) => return End::Dropped(why),
        };
        if !again {
            for (step, after) in &stream.steps {
                self.tell.at(started + *after, News::Step((*step).into()));
            }
        }
        progress.demuxer = progress.demuxer.resumed();
        let mut join = again.then(|| Join::new(progress, Instant::now() + LOOKING));
        let mut buffer = vec![0; 64 * 1024];
        let mut first = true;
        // If this connection ends without getting anywhere.
        let fruitless = std::mem::replace(&mut progress.fruitless, false);
        loop {
            let got = match stream.read(&mut buffer) {
                Ok(0) => return End::Dropped("the stream ended".into()),
                Ok(got) => got,
                Err(why) => return End::Dropped(why),
            };
            if std::mem::take(&mut first) && !again {
                let kind = if stream.kind.is_empty() { "no type" } else { &stream.kind };
                self.tell.step(format!("first data, {kind}"));
                if buffer[..got].starts_with(b"#EXTM3U") {
                    return End::Dropped(HLS.into());
                }
            }
            let lost = progress.demuxer.lost;
            let items = progress.demuxer.feed(&buffer[..got]);
            let lost = progress.demuxer.lost - lost;
            self.count.change(|stats| (stats.read, stats.lost) = (stats.read + got, stats.lost + lost));
            for item in items {
                let item = match item {
                    Item::Tracks(tracks) if again && tracks == progress.tracks => continue,
                    Item::Tracks(_) if again => return End::Changed,
                    Item::Tracks(tracks) => {
                        progress.tracks.clone_from(&tracks);
                        Item::Tracks(tracks)
                    }
                    Item::Packet(mut packet) => {
                        if let Some(pts) = packet.pts {
                            let known = progress.clock.astray.contains_key(&packet.pid);
                            let by = progress.clock.astray(packet.pid, pts);
                            if !known && by != 0 {
                                let (pid, by) = (packet.pid, by / (SECOND / 1000));
                                self.tell
                                    .step(format!("track {pid}'s times aren't the others', so they're moved {by} ms"));
                            }
                            packet.pts = Some(pts + by);
                        }
                        if let Some(joining) = &mut join {
                            let look = !fruitless && Instant::now() < joining.until;
                            if !joining.take(&packet, &mut progress.clock, look) {
                                progress.fruitless = progress.dropped.is_some();
                                continue;
                            }
                            if joining.tracks.is_empty() {
                                join = None;
                            }
                        }
                        packet.pts = packet.pts.map(|pts| progress.clock.place(packet.pid, pts));
                        if let Some(since) = progress.dropped.take() {
                            self.tell.news(News::Resumed(since.elapsed()));
                            progress.fruitless = false;
                        }
                        self.waiting.fetch_add(packet.data.len(), Ordering::Relaxed);
                        Item::Packet(packet)
                    }
                };
                if self.items.send(Ok(item)).is_err() {
                    return End::Finished;
                }
            }
            while self.waiting.load(Ordering::Relaxed) > MOST_WAITING {
                if self.closer.is_closed() {
                    return End::Finished;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Keeps a stream's times running on, whatever its own clock does.
#[derive(Default)]
struct Clock {
    /// What's added to the stream's times, and what was before its last jump: for a while, some of its
    /// tracks can still be on the old times.
    shift: i64,
    before: i64,
    /// The time of the last packet passed on, for each track.
    last: HashMap<u16, i64>,
    /// What to add to each track's times first, for one that's on a clock of its own.
    astray: HashMap<u16, i64>,
}

impl Clock {
    /// What to add to a track's times for them to go with the others'. A channel can send sound whose
    /// times are minutes or hours from the picture's. What's sent together is meant together, near enough.
    fn astray(&mut self, track: u16, pts: i64) -> i64 {
        let others = self.last.values().max().map(|last| last - self.shift);
        let by = others.map(|others| others - pts).filter(|by| by.abs() > JUMP).unwrap_or(0);
        *self.astray.entry(track).or_insert(by)
    }

    fn place(&mut self, track: u16, pts: i64) -> i64 {
        let time = match self.last.get(&track).copied() {
            None => pts + self.shift,
            Some(last) => {
                let near = [self.shift, self.before].map(|shift| pts + shift);
                near.into_iter().find(|time| (time - last).abs() <= JUMP).unwrap_or_else(|| {
                    let time = last + PICTURE;
                    self.jump(pts, time);
                    time
                })
            }
        };
        self.last.insert(track, time);
        time
    }

    fn jump(&mut self, pts: i64, time: i64) {
        self.before = std::mem::replace(&mut self.shift, time - pts);
    }
}

/// Finds where a new connection carries on from the last. Servers send the last while again when
/// they're asked, so the picture that came last is usually in there.
struct Join {
    /// Tracks still to find their place.
    tracks: HashMap<u16, Codec>,
    /// Whether the new connection starts before the picture it's looking for.
    overlaps: Option<bool>,
    /// When to stop looking.
    until: Instant,
}

impl Join {
    fn new(progress: &Progress, until: Instant) -> Join {
        let known = |track: &&Track| progress.clock.last.contains_key(&track.pid);
        Join { tracks: progress.tracks.iter().filter(known).map(|t| (t.pid, t.codec)).collect(), overlaps: None, until }
    }

    /// Whether to pass a packet on. Without `look`, any complete picture will do.
    fn take(&mut self, packet: &Packet, clock: &mut Clock, look: bool) -> bool {
        let Some(&codec) = self.tracks.get(&packet.pid) else { return true };
        let (Some(pts), Some(&last)) = (packet.pts, clock.last.get(&packet.pid)) else { return false };
        let after = pts + clock.shift - last;
        let elsewhere = !(-BEHIND..=AHEAD).contains(&after) || (!look && after < 0);
        if !codec.is_video() {
            // Once the picture has found its place, if the clock has started again.
            let keep = after > 0 && !elsewhere;
            if keep {
                self.tracks.remove(&packet.pid);
            }
            return keep;
        }
        if after == 0 {
            // Pictures aren't sent in the order they're shown, but the ones after this are all new.
            self.tracks.remove(&packet.pid);
            return false;
        }
        let overlaps = !elsewhere && *self.overlaps.get_or_insert(after < 0);
        let missed = elsewhere || after > if overlaps { MISSED } else { 0 };
        let keep = missed && video::start(codec, &packet.data).is_some();
        if keep {
            if elsewhere {
                clock.jump(pts, last + PICTURE);
            }
            self.tracks.remove(&packet.pid);
        }
        keep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIDEO: u16 = 256;
    const SOUND: u16 = 257;

    /// A real stream's packets: its first is a complete picture, the rest aren't.
    fn stream() -> (Vec<Track>, Vec<Packet>) {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../stream/tests/data/h264-720p-aac.ts");
        let (mut tracks, mut packets) = (Vec::new(), Vec::new());
        for item in Demuxer::default().feed(&std::fs::read(file).unwrap()) {
            match item {
                Item::Tracks(found) => tracks = found,
                Item::Packet(packet) => packets.push(packet),
            }
        }
        (tracks, packets)
    }

    /// What's passed on of a stream that drops after `first` packets, with `then` sent on connecting
    /// again.
    fn rejoined(first: usize, then: &[Packet], look: bool) -> (Vec<(u16, i64)>, usize) {
        let (tracks, packets) = stream();
        let mut progress = Progress { tracks, ..Progress::default() };
        let mut out = Vec::new();
        for packet in &packets[..first] {
            out.push((packet.pid, progress.clock.place(packet.pid, packet.pts.unwrap())));
        }
        let mut join = Join::new(&progress, Instant::now());
        for packet in then {
            if join.take(packet, &mut progress.clock, look) {
                out.push((packet.pid, progress.clock.place(packet.pid, packet.pts.unwrap())));
            }
        }
        (out, join.tracks.len())
    }

    fn all(packets: &[Packet]) -> Vec<(u16, i64)> {
        packets.iter().map(|p| (p.pid, p.pts.unwrap())).collect()
    }

    fn moved(by: i64) -> Vec<Packet> {
        let moved = |p: Packet| Packet { pts: p.pts.map(|pts| pts + by), ..p };
        stream().1.into_iter().map(moved).collect()
    }

    fn of(track: u16, all: &[(u16, i64)]) -> Vec<i64> {
        all.iter().filter(|(pid, _)| *pid == track).map(|(_, time)| *time).collect()
    }

    #[test]
    fn what_was_sent_before_is_skipped_and_nothing_is_missed() {
        let (_, packets) = stream();
        for first in 6..packets.len() - 6 {
            let (out, unplaced) = rejoined(first, &packets, true);
            for track in [VIDEO, SOUND] {
                assert_eq!(of(track, &out), of(track, &all(&packets)), "dropped after {first}");
            }
            assert_eq!(unplaced, 0);
        }
    }

    #[test]
    fn after_a_gap_it_starts_from_the_next_complete_picture() {
        let (_, packets) = stream();
        let before = of(VIDEO, &all(&packets));
        // A long one is closed up, rather than leaving the picture still for as long.
        for (gap, shift) in [(5 * SECOND, 0), (20 * SECOND, before.last().unwrap() + PICTURE - before[0] - 20 * SECOND)]
        {
            let (out, unplaced) = rejoined(packets.len(), &moved(gap), true);
            let after: Vec<i64> = before.iter().map(|time| time + gap + shift).collect();
            assert_eq!(of(VIDEO, &out)[before.len()..], after);
            assert_eq!(unplaced, 0);
        }
        let later = moved(20 * SECOND);
        // Joining partway, that's the file's second complete one: its eleventh picture.
        let first = later.iter().position(|p| p.pid == VIDEO).unwrap();
        let (out, unplaced) = rejoined(packets.len(), &later[first + 1..], true);
        let after = &of(VIDEO, &out)[before.len()..];
        assert_eq!((after.len(), after[0]), (before.len() - 10, before.last().unwrap() + PICTURE));
        assert_eq!(unplaced, 0);
    }

    #[test]
    fn a_stream_that_starts_its_clock_again_runs_on() {
        let (_, packets) = stream();
        let (video, sound) = (of(VIDEO, &all(&packets)), of(SOUND, &all(&packets)));
        for by in [-40_000 * SECOND, 5_000 * SECOND] {
            // On a new connection, and in the middle of one.
            let (joined, unplaced) = rejoined(packets.len(), &moved(by), true);
            assert_eq!(unplaced, 0);
            let mut clock = Clock::default();
            let mut within = Vec::new();
            for packet in packets.iter().chain(&moved(by)) {
                within.push((packet.pid, clock.place(packet.pid, packet.pts.unwrap())));
            }
            for out in [joined, within] {
                let (new_video, new_sound) = (of(VIDEO, &out), of(SOUND, &out));
                let step = |new: &[i64], old: &[i64]| new[old.len()] - old.iter().max().unwrap();
                assert!((-SECOND..SECOND).contains(&step(&new_video, &video)), "{new_video:?}");
                // Sound stays with the picture.
                let apart = new_sound.last().unwrap() - new_video.last().unwrap();
                assert_eq!(apart, sound.last().unwrap() - video.last().unwrap());
            }
        }
    }

    #[test]
    fn a_film_that_starts_again_carries_on_from_its_start() {
        let (_, packets) = stream();
        let (video, sound) = (of(VIDEO, &all(&packets)), of(SOUND, &all(&packets)));
        assert_eq!(rejoined(packets.len(), &packets, true).0.len(), packets.len());
        let (out, unplaced) = rejoined(packets.len(), &packets, false);
        assert_eq!(unplaced, 0);
        let (again, heard) = (of(VIDEO, &out), of(SOUND, &out));
        assert_eq!((again.len(), again[video.len()]), (2 * video.len(), video.last().unwrap() + PICTURE));
        assert!(heard.windows(2).all(|w| w[1] > w[0]), "{heard:?}");
        assert!(heard.len() > sound.len());
    }

    #[test]
    fn a_track_on_a_clock_of_its_own_goes_with_the_others() {
        let (tracks, packets) = stream();
        let (video, sound) = (of(VIDEO, &all(&packets)), of(SOUND, &all(&packets)));
        for by in [-40_000 * SECOND, -60 * SECOND, 60 * SECOND, 5_000 * SECOND] {
            let mut progress = Progress { tracks: tracks.clone(), ..Progress::default() };
            let mut out = Vec::new();
            // It drops halfway, and the server sends it all again.
            for (count, again) in [(packets.len() / 2, false), (packets.len(), true)] {
                let mut join = again.then(|| Join::new(&progress, Instant::now()));
                for mut packet in stream().1.into_iter().take(count) {
                    let pts = packet.pts.unwrap() + if packet.pid == SOUND { by } else { 0 };
                    let pts = pts + progress.clock.astray(packet.pid, pts);
                    packet.pts = Some(pts);
                    if join.as_mut().is_none_or(|join| join.take(&packet, &mut progress.clock, true)) {
                        out.push((packet.pid, progress.clock.place(packet.pid, pts)));
                    }
                }
            }
            assert_eq!(of(VIDEO, &out), video);
            let heard = of(SOUND, &out);
            let moved = heard[0] - sound[0];
            assert!(moved.abs() < SECOND, "{by} leaves it {moved} out");
            assert_eq!(heard, sound.iter().map(|time| time + moved).collect::<Vec<_>>());
        }
        // One that's only a little out is meant to be.
        let mut clock = Clock::default();
        clock.place(VIDEO, 100 * SECOND);
        assert_eq!((clock.astray(SOUND, 95 * SECOND), clock.astray(SOUND, 0)), (0, 0));
    }

    #[test]
    fn a_track_still_on_the_old_times_doesnt_move_the_others() {
        let mut clock = Clock::default();
        clock.place(VIDEO, 1000 * SECOND);
        clock.place(SOUND, 999 * SECOND);
        assert_eq!(clock.place(VIDEO, 0), 1000 * SECOND + PICTURE);
        assert_eq!(clock.place(SOUND, 999 * SECOND + 1), 999 * SECOND + 1);
        assert_eq!(clock.place(VIDEO, PICTURE), 1000 * SECOND + 2 * PICTURE);
        assert_eq!(clock.place(SOUND, -SECOND), 999 * SECOND + PICTURE);
    }
}
