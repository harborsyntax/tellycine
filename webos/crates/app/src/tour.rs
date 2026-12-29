//! Changes channel by itself in the ways someone would, to time it without anyone pressing keys.

use platform::keys::Key;
use std::time::{Duration, Instant};

/// How long a channel plays before the next, and how long it gets to start.
const PLAY: Duration = Duration::from_secs(4);
const GIVE_UP: Duration = Duration::from_secs(12);
const QUICK: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Presses a key, then lets the channel play.
    Press(Key),
    /// Presses a key and goes straight on.
    Pass(Key),
    /// Drops the connection, then lets it recover.
    Cut,
}

#[derive(Debug, PartialEq)]
pub enum Do {
    Press(Key),
    Cut,
}

pub struct Tour {
    steps: std::vec::IntoIter<Step>,
    last: Option<Step>,
    since: Instant,
    playing_since: Option<Instant>,
    results: Vec<String>,
}

impl Tour {
    pub fn new(now: Instant) -> Tour {
        use Step::{Cut, Pass, Press};
        let mut steps = vec![Press(Key::ChannelUp); 4];
        steps.extend([Press(Key::ChannelDown); 4]);
        steps.extend([Pass(Key::ChannelUp); 4]);
        steps.extend([Press(Key::ChannelUp), Press(Key::Blue), Press(Key::Blue), Cut]);
        Tour { steps: steps.into_iter(), last: None, since: now, playing_since: None, results: Vec::new() }
    }

    /// What to do now, if it's time for something. The results so far are in `results` once it's over.
    pub fn step(&mut self, now: Instant, playing: bool, result: impl FnOnce() -> String) -> Option<Do> {
        if self.over() {
            return None;
        }
        if !playing {
            self.playing_since = None;
        } else {
            self.playing_since.get_or_insert(now);
        }
        let done = match self.last {
            Some(Step::Pass(_)) => now - self.since >= QUICK,
            Some(Step::Cut) => now - self.since >= GIVE_UP,
            _ => self.playing_since.is_some_and(|since| now - since >= PLAY) || now - self.since >= GIVE_UP,
        };
        if !done {
            return None;
        }
        if !matches!(self.last, Some(Step::Pass(_))) {
            self.results.push(result());
        }
        (self.last, self.since, self.playing_since) = (self.steps.next(), now, None);
        match self.last? {
            Step::Press(key) | Step::Pass(key) => Some(Do::Press(key)),
            Step::Cut => Some(Do::Cut),
        }
    }

    pub fn over(&self) -> bool {
        self.steps.len() == 0 && self.last.is_none()
    }

    pub fn results(&self) -> &[String] {
        &self.results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_lets_channels_play_and_gives_up_on_dead_ones() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut tour = Tour::new(start);
        let result = || "x".to_owned();
        assert_eq!(tour.step(at(1000), true, result), None);
        assert_eq!(tour.step(at(5000), true, result), Some(Do::Press(Key::ChannelUp)));
        assert_eq!(tour.step(at(5100), false, result), None);
        assert_eq!(tour.step(at(17_000), false, result), Some(Do::Press(Key::ChannelUp)));
        let (mut now, mut done) = (17_000, Vec::new());
        while !tour.over() {
            now += 20;
            done.extend(tour.step(at(now), true, result));
        }
        assert_eq!(done.len(), 14);
        assert_eq!(done.last(), Some(&Do::Cut));
        // One for each that was let play, and the first.
        assert_eq!(tour.results().len(), 13);
    }
}
