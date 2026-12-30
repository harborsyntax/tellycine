//! Tries the ways there might be of having two channels' sounds play together, one after another, to see
//! which the TV takes. Temporary, until that's settled.

use crate::decoder::Way;
use std::time::{Duration, Instant};

/// How long a channel plays by itself in between, how long it gets to start, and how long each part of a
/// test lasts.
const ALONE: Duration = Duration::from_secs(4);
const GIVE_UP: Duration = Duration::from_secs(15);
const PART: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Alone,
    First,
    Second,
    Again,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Starts two channels this way, for the test with this number.
    Start(Way, usize),
    /// Has the second be heard instead of the first.
    Swap,
    /// Opens the first again while the second plays, as changing its channel would.
    Reopen,
    /// Goes back to one.
    Leave,
    /// There are no more.
    End,
}

pub struct Compare {
    done: usize,
    stage: Stage,
    since: Instant,
    playing_since: Option<Instant>,
}

impl Compare {
    pub fn new(now: Instant) -> Compare {
        Compare { done: 0, stage: Stage::Alone, since: now, playing_since: None }
    }

    /// What to do now, if it's time for something. `playing` is whether the first channel is.
    pub fn step(&mut self, now: Instant, playing: bool) -> Option<Do> {
        self.playing_since = if playing { self.playing_since.or(Some(now)) } else { None };
        let ready = match self.stage {
            Stage::Alone => self.playing_since.is_some_and(|since| now - since.max(self.since) >= ALONE),
            _ => now - self.since >= PART,
        };
        if !ready && (self.stage != Stage::Alone || now - self.since < GIVE_UP) {
            return None;
        }
        self.since = now;
        let (stage, what) = match self.stage {
            Stage::Alone => match Way::ALL.get(self.done) {
                Some(way) => {
                    self.done += 1;
                    (Stage::First, Do::Start(*way, self.done))
                }
                None => (Stage::Alone, Do::End),
            },
            Stage::First => (Stage::Second, Do::Swap),
            Stage::Second => (Stage::Again, Do::Reopen),
            Stage::Again => (Stage::Alone, Do::Leave),
        };
        self.stage = stage;
        Some(what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_through_every_way_even_if_the_channel_never_comes_back() {
        let start = Instant::now();
        for playing in [true, false] {
            let mut compare = Compare::new(start);
            let mut done = Vec::new();
            for ms in (0..180_000).step_by(100) {
                done.extend(compare.step(start + Duration::from_millis(ms), playing));
                if done.last() == Some(&Do::End) {
                    break;
                }
            }
            assert_eq!(done.len(), Way::ALL.len() * 4 + 1);
            assert_eq!(done[..4], [Do::Start(Way::ALL[0], 1), Do::Swap, Do::Reopen, Do::Leave]);
        }
    }
}
