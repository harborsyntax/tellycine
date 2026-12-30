//! Times in words, where the TV is.

use platform::device::local;

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 60 * MINUTE;
const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// "19:05"
pub fn clock(time: i64) -> String {
    let time = local(time);
    format!("{:02}:{:02}", time.hour, time.minute)
}

/// "19:05 – 20:00"
pub fn span(start: i64, stop: i64) -> String {
    format!("{} – {}", clock(start), clock(stop))
}

/// "Today", "Tomorrow", or the day's name.
pub fn day(time: i64, now: i64) -> &'static str {
    let is = |other: i64| {
        let (a, b) = (local(time), local(other));
        (a.year, a.day_of_year) == (b.year, b.day_of_year)
    };
    if is(now) {
        "Today"
    } else if is(now + 24 * HOUR) {
        "Tomorrow"
    } else {
        DAYS[local(time).weekday]
    }
}

/// The start of the half-hour a time is in.
pub fn half_hour(time: i64) -> i64 {
    time - time.rem_euclid(30 * MINUTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_named() {
        let now = platform::device::now();
        assert_eq!(day(now, now), "Today");
        assert_eq!(day(now + 24 * HOUR, now), "Tomorrow");
        assert_eq!(day(now + 48 * HOUR, now), DAYS[(local(now).weekday + 2) % 7]);
        assert_eq!(half_hour(5 * HOUR + 1799), 5 * HOUR);
    }
}
