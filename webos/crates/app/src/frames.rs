//! How evenly frames reach the screen.

use std::time::Duration;

/// Times between frames, while something moves.
#[derive(Default)]
pub struct Frames(Vec<Duration>);

#[derive(Debug, PartialEq)]
pub struct Summary {
    pub frames: usize,
    pub per_second: f64,
    pub worst: Duration,
    /// Refreshes of the screen that showed the same frame again because the next wasn't ready.
    pub missed: usize,
}

impl Frames {
    pub fn add(&mut self, since_last: Duration) {
        self.0.push(since_last);
    }

    /// `refresh` is the time between the screen's refreshes.
    pub fn summary(&self, refresh: Duration) -> Option<Summary> {
        let total: Duration = self.0.iter().sum();
        if total.is_zero() {
            return None;
        }
        let missed = |t: &Duration| ((t.as_secs_f64() / refresh.as_secs_f64()).round() as usize).saturating_sub(1);
        Some(Summary {
            frames: self.0.len(),
            per_second: self.0.len() as f64 / total.as_secs_f64(),
            worst: *self.0.iter().max()?,
            missed: self.0.iter().map(missed).sum(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH: Duration = Duration::from_micros(16_667);

    #[test]
    fn a_late_frame_counts_the_refreshes_it_missed() {
        let mut frames = Frames::default();
        for ms in [16, 17, 50, 17] {
            frames.add(Duration::from_millis(ms));
        }
        let summary = frames.summary(REFRESH).unwrap();
        assert_eq!((summary.frames, summary.missed), (4, 2));
        assert_eq!(summary.worst, Duration::from_millis(50));
        assert_eq!(summary.per_second, 40.0);
    }

    #[test]
    fn nothing_drawn_has_no_summary() {
        assert_eq!(Frames::default().summary(REFRESH), None);
    }
}
