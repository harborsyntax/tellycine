//! Has a refresh give way to what's playing, as the Android app does, so that a channel doesn't
//! stutter while a guide is downloaded and imported.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Whether something's playing, which whoever plays it keeps up to date.
pub type Playing = Arc<AtomicBool>;

/// How many times as long as it worked a refresh then rests: it works a quarter of the time.
const REST: u32 = 3;
const LONGEST_REST: Duration = Duration::from_secs(5);
/// What a refresh downloads in a second, at most: 1 MB, for a 100 MB guide in under two minutes.
const BYTES: u64 = 1024 * 1024;

/// Spreads one thread's work out.
pub struct Pacer {
    playing: Playing,
    since: Instant,
}

impl Pacer {
    pub fn new(playing: &Playing) -> Pacer {
        Pacer { playing: playing.clone(), since: Instant::now() }
    }

    /// Part of the work is done: rests before the next if something's playing.
    pub fn step(&mut self) {
        if self.playing.load(Ordering::Relaxed) {
            sleep(rest(self.since.elapsed()));
        }
        self.since = Instant::now();
    }
}

fn rest(worked: Duration) -> Duration {
    (worked * REST).min(LONGEST_REST)
}

/// Keeps a download from crowding out the stream.
pub struct Throttle {
    playing: Playing,
    /// Since when it's been held back, and how much has arrived.
    since: Option<Instant>,
    bytes: u64,
}

impl Throttle {
    pub fn new(playing: &Playing) -> Throttle {
        Throttle { playing: playing.clone(), since: None, bytes: 0 }
    }

    /// More has arrived: waits if it's too much too soon.
    pub fn took(&mut self, bytes: usize) {
        if !self.playing.load(Ordering::Relaxed) {
            (self.since, self.bytes) = (None, 0);
            return;
        }
        let since = *self.since.get_or_insert_with(Instant::now);
        self.bytes += bytes as u64;
        sleep(ahead(self.bytes, since.elapsed()));
    }
}

/// How much sooner than it should be so many bytes have arrived.
fn ahead(bytes: u64, elapsed: Duration) -> Duration {
    Duration::from_micros(bytes * 1_000_000 / BYTES).saturating_sub(elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_is_a_quarter_of_the_time_and_downloads_a_megabyte_a_second() {
        assert_eq!(rest(Duration::from_millis(40)), Duration::from_millis(120));
        assert_eq!(rest(Duration::from_secs(60)), LONGEST_REST);
        assert_eq!(ahead(3 * BYTES, Duration::from_secs(1)), Duration::from_secs(2));
        assert_eq!(ahead(BYTES, Duration::from_secs(4)), Duration::ZERO);
    }

    #[test]
    fn it_only_waits_while_something_plays() {
        let playing = Playing::default();
        let started = Instant::now();
        let (mut throttle, mut pacer) = (Throttle::new(&playing), Pacer::new(&playing));
        throttle.took(1 << 30);
        pacer.step();
        assert!(started.elapsed() < Duration::from_millis(500));
        playing.store(true, Ordering::Relaxed);
        let started = Instant::now();
        throttle.took(100 * 1024);
        assert!(started.elapsed() >= Duration::from_millis(90));
    }
}
