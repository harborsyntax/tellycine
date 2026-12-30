//! Changes channel or goes through the guide by itself in the ways someone would, to time it without
//! anyone pressing keys.

use platform::keys::Key;
use std::time::{Duration, Instant};

/// How long a channel plays before the next, and how long it gets to start.
const PLAY: Duration = Duration::from_secs(4);
const GIVE_UP: Duration = Duration::from_secs(12);
const QUICK: Duration = Duration::from_millis(120);
/// How long a key's held, how often that repeats it, and how long to look around afterwards.
const HELD: Duration = Duration::from_secs(4);
const REPEAT: Duration = Duration::from_millis(50);
const LOOK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    /// Presses a key, then lets the channel play.
    Press(Key),
    /// Presses a key and goes straight on.
    Pass(Key),
    /// Holds a key down, then lets things settle.
    Hold(Key),
    /// Drops the connection, then lets it recover.
    Cut,
    /// Shows channels' logos or doesn't.
    Logos(bool),
}

#[derive(Debug, PartialEq)]
pub enum Do {
    Press(Key),
    /// A key that's being held.
    Repeat(Key),
    Cut,
    Logos(bool),
}

pub struct Tour {
    steps: std::vec::IntoIter<Step>,
    last: Option<Step>,
    since: Instant,
    /// When a held key was last repeated.
    repeated: Instant,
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
        Tour::of(steps, now)
    }

    /// Goes through the channel list and the guide instead, for a while without logos.
    pub fn guide(now: Instant) -> Tour {
        use Step::{Hold, Logos, Pass};
        let mut steps = vec![Pass(Key::Left), Hold(Key::Down), Hold(Key::Up), Pass(Key::Right)];
        for logos in [true, false, true] {
            steps.push(Logos(logos));
            steps.extend([Hold(Key::Down), Hold(Key::Right), Hold(Key::ChannelDown), Hold(Key::Left), Hold(Key::Up)]);
        }
        steps.push(Pass(Key::Guide));
        Tour::of(steps, now)
    }

    fn of(steps: Vec<Step>, now: Instant) -> Tour {
        let steps = steps.into_iter();
        Tour { steps, last: None, since: now, repeated: now, playing_since: None, results: Vec::new() }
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
        if let Some(Step::Hold(key)) = self.last
            && now - self.since < HELD
            && now - self.repeated >= REPEAT
        {
            self.repeated = now;
            return Some(Do::Repeat(key));
        }
        let done = match self.last {
            Some(Step::Hold(_)) => now - self.since >= HELD + LOOK,
            Some(Step::Pass(_) | Step::Logos(_)) => now - self.since >= QUICK,
            Some(Step::Cut) => now - self.since >= GIVE_UP,
            _ => self.playing_since.is_some_and(|since| now - since >= PLAY) || now - self.since >= GIVE_UP,
        };
        if !done {
            return None;
        }
        if !matches!(self.last, Some(Step::Pass(_) | Step::Hold(_) | Step::Logos(_))) {
            self.results.push(result());
        }
        (self.last, self.since, self.playing_since) = (self.steps.next(), now, None);
        match self.last? {
            Step::Press(key) | Step::Pass(key) | Step::Hold(key) => Some(Do::Press(key)),
            Step::Cut => Some(Do::Cut),
            Step::Logos(on) => Some(Do::Logos(on)),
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
    fn held_keys_repeat_and_then_things_settle() {
        let start = Instant::now();
        let mut tour = Tour::guide(start);
        let mut done = Vec::new();
        let mut now = 5000;
        while !tour.over() {
            done.extend(tour.step(start + Duration::from_millis(now), true, String::new).map(|what| (now, what)));
            now += 10;
        }
        let first = done.iter().position(|(_, what)| *what == Do::Press(Key::Down)).unwrap();
        let next = done.iter().position(|(_, what)| *what == Do::Press(Key::Up)).unwrap();
        assert!((75..=81).contains(&(next - first)), "{}", next - first);
        assert!((5000..5100).contains(&(done[next].0 - done[first].0)));
        assert!(now < 120_000);
    }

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
