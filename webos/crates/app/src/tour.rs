//! Plays every channel in turn without anyone pressing keys, forwards then backwards, so each is
//! timed twice after a different channel.

use std::time::{Duration, Instant};

/// How long a channel gets to start.
const GIVE_UP: Duration = Duration::from_secs(15);

/// A channel, and which of the player's settings to try on it.
pub type Stop = (usize, usize);

pub struct Tour {
    order: Vec<Stop>,
    /// How long each plays before the next.
    play: Duration,
    at: usize,
    since: Instant,
    playing_since: Option<Instant>,
    results: Vec<(Stop, String)>,
}

impl Tour {
    pub fn new(channels: usize, now: Instant) -> Tour {
        let order = (0..channels).chain((0..channels).rev().skip(1)).map(|channel| (channel, 0)).collect();
        Tour { order, play: Duration::from_secs(6), at: 0, since: now, playing_since: None, results: Vec::new() }
    }

    /// Every setting on the last two channels, which is enough: what's compared is the decoder, and it
    /// takes as long whatever the channel.
    pub fn of_trials(channels: usize, trials: usize, now: Instant) -> Tour {
        let order = (0..trials)
            .flat_map(|trial| (channels.saturating_sub(2)..channels).map(move |channel| (channel, trial)))
            .collect();
        Tour { order, play: Duration::from_millis(2500), ..Tour::new(channels, now) }
    }

    pub fn first(&self) -> Stop {
        self.order[0]
    }

    /// The channel to change to now, if it's time. `None` inside means the tour is over.
    pub fn step(&mut self, now: Instant, playing: bool, status: &str) -> Option<Option<Stop>> {
        if playing && self.playing_since.is_none() {
            self.playing_since = Some(now);
        }
        let done = match self.playing_since {
            Some(since) => now - since >= self.play,
            None => now - self.since >= GIVE_UP || status.starts_with("Failed"),
        };
        if !done {
            return None;
        }
        let result =
            if self.playing_since.is_some() || status.starts_with("Failed") { status } else { "Never started" };
        self.results.push((self.order[self.at], result.to_owned()));
        self.at += 1;
        self.since = now;
        self.playing_since = None;
        Some(self.order.get(self.at).copied())
    }

    pub fn results(&self) -> &[(Stop, String)] {
        &self.results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_there_and_back_and_gives_up_on_a_dead_channel() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut tour = Tour::new(2, start);
        assert_eq!(tour.first(), (0, 0));
        assert_eq!(tour.step(at(1), true, "Playing"), None);
        assert_eq!(tour.step(at(6), true, "Playing"), None);
        assert_eq!(tour.step(at(7), true, "Playing"), Some(Some((1, 0))));
        assert_eq!(tour.step(at(21), false, "Opening..."), None);
        assert_eq!(tour.step(at(22), false, "Opening..."), Some(Some((0, 0))));
        assert_eq!(tour.step(at(23), false, "Failed: x"), Some(None));
        let results: Vec<_> = tour.results().iter().map(|((c, _), r)| (*c, r.as_str())).collect();
        assert_eq!(results, [(0, "Playing"), (1, "Never started"), (0, "Failed: x")]);
    }
}
