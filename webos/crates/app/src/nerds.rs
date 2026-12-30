//! Stats for nerds: how the picture, sound and connection are doing, once a second.

use crate::library::crowd;
use crate::look::{BACK, FAINT, LEFT, TEXT};
use player::{Format, Stats};
use std::time::{Duration, Instant};
use stream::ts::Codec;
use ui::{Canvas, Style};

const SECOND: Duration = Duration::from_secs(1);
const HEAD: Style = Style::bold(24.0);
const PLAIN: Style = Style::regular(24.0);

type Lines = Vec<(&'static str, String)>;

/// What's known of the channel that's playing.
pub struct Now<'a> {
    pub format: Option<&'a Format>,
    /// `None` for LG's own player, which doesn't say.
    pub stats: Option<Stats>,
    /// How long the picture took to appear.
    pub opened: Option<Duration>,
    /// How big the window is, and the memory used in MB.
    pub window: (i32, i32),
    pub memory: Option<u64>,
}

#[derive(Default)]
pub struct Nerds {
    pub lines: Lines,
    /// When it was last worked out, and how much had been read by then.
    last: Option<(Instant, usize)>,
}

pub fn video(format: &Format) -> String {
    let codec = match format.video {
        Codec::H264 => "H.264",
        Codec::Hevc => "HEVC",
        Codec::Mpeg2 => "MPEG-2",
        _ => "unknown",
    };
    let picture = &format.picture;
    let mut out = format!("{codec}, {}×{}", picture.width, picture.height);
    if let Some((frames, seconds)) = picture.rate.filter(|(_, seconds)| *seconds > 0) {
        let rate = f64::from(frames) / f64::from(seconds);
        let rate = format!("{rate:.2}");
        out += &format!(", {} frames a second", rate.trim_end_matches('0').trim_end_matches('.'));
    }
    if picture.interlaced {
        out += ", interlaced";
    }
    match picture.colour.map(|c| c.transfer) {
        Some(16) => out += ", HDR10",
        Some(18) => out += ", HLG",
        _ => {}
    }
    out
}

pub fn sound(format: &Format) -> String {
    let Some((codec, sound)) = &format.audio else { return "none that can be played".into() };
    let codec = match codec {
        Codec::Aac => "AAC",
        Codec::Ac3 => "Dolby Digital",
        Codec::Eac3 => "Dolby Digital Plus",
        Codec::MpegAudio => "MPEG audio as Dolby Digital",
        _ => "unknown",
    };
    let channels = match sound.channels {
        1 => "mono".into(),
        2 => "stereo".into(),
        6 => "5.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    };
    format!("{codec}, {channels}, {} kHz", f64::from(sound.rate) / 1000.0)
}

fn work_out(what: &Now, rate: Option<f64>) -> Lines {
    let mut lines = Vec::new();
    if let Some(format) = what.format {
        lines.push(("Picture", video(format)));
        // LG's player doesn't say what the sound is.
        if what.stats.is_some() {
            lines.push(("Sound", sound(format)));
        }
    }
    if let Some(stats) = what.stats {
        let rate = rate.map_or_else(|| "…".into(), |rate| format!("{rate:.1} Mb/s"));
        lines.push(("Coming in", format!("{rate}, {:.1} s ahead", stats.ahead.as_secs_f64())));
        lines.push(("Pictures", format!("{} shown, {} dropped", crowd(stats.shown), crowd(stats.dropped))));
        let times = if stats.drops == 1 { "once" } else { &format!("{} times", stats.drops) };
        let drops = if stats.drops == 0 { "never lost".into() } else { format!("lost {times}") };
        lines.push(("Connection", format!("{drops}, {} packets missing", crowd(stats.lost))));
    } else if what.format.is_some() {
        lines.push(("Player", "LG's own".into()));
    }
    if let Some(opened) = what.opened {
        lines.push(("Opened in", format!("{:.2} s", opened.as_secs_f64())));
    }
    let memory = what.memory.map_or_else(String::new, |mb| format!(", {mb} MB used"));
    lines.push(("App", format!("{}×{}{memory}", what.window.0, what.window.1)));
    lines
}

impl Nerds {
    /// Works it all out again if it's been a second.
    pub fn update<'a>(&mut self, now: Instant, what: impl FnOnce() -> Now<'a>) {
        if self.last.is_some_and(|(last, _)| now - last < SECOND) {
            return;
        }
        let what = what();
        let read = what.stats.map_or(0, |stats| stats.read);
        // A channel that's just been opened starts from nothing.
        let rate = self
            .last
            .filter(|(_, before)| (1..=read).contains(before))
            .map(|(last, before)| (read - before) as f64 * 8.0 / 1e6 / (now - last).as_secs_f64());
        self.lines = work_out(&what, rate);
        self.last = Some((now, read));
    }

    /// When there's more to say.
    pub fn wakes(&self) -> Option<Instant> {
        self.last.map(|(last, _)| last + SECOND)
    }
}

pub fn draw(lines: &[(&'static str, String)], canvas: &mut Canvas) {
    if lines.is_empty() {
        return;
    }
    let widest = lines.iter().map(|(_, value)| canvas.width(PLAIN, value)).fold(0.0, f32::max);
    // In steps, so it doesn't change size with every digit.
    let width = 204.0 + (widest / 60.0).ceil() * 60.0 + 28.0;
    canvas.round([LEFT - 24.0, 60.0, width, 28.0 + lines.len() as f32 * 34.0], 14.0, BACK);
    for (i, (name, value)) in lines.iter().enumerate() {
        let y = 100.0 + i as f32 * 34.0;
        canvas.text(LEFT, y, HEAD, FAINT, name);
        canvas.text(LEFT + 180.0, y, PLAIN, TEXT, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stream::audio::Sound;
    use stream::video::{Colour, Picture};

    #[test]
    fn it_says_what_the_channel_is_and_how_its_doing() {
        let hdr = Colour { transfer: 16, primaries: 9, matrix: 9, full_range: false };
        let format = Format {
            video: Codec::Hevc,
            picture: Picture {
                width: 3840,
                height: 2160,
                rate: Some((30_000, 1001)),
                colour: Some(hdr),
                ..Picture::default()
            },
            mastering: None,
            audio: Some((Codec::Eac3, Sound { channels: 6, rate: 48_000 })),
        };
        let start = Instant::now();
        let mut stats =
            Stats { read: 1_000_000, shown: 12_345, ahead: Duration::from_millis(1250), ..Stats::default() };
        let mut nerds = Nerds::default();
        let mut at = |ms: u64, stats: Stats| {
            nerds.update(start + Duration::from_millis(ms), || Now {
                format: Some(&format),
                stats: Some(stats),
                opened: None,
                window: (1884, 1060),
                memory: Some(88),
            });
            nerds.lines.clone()
        };
        let lines = at(0, stats);
        assert_eq!(lines[0].1, "HEVC, 3840×2160, 29.97 frames a second, HDR10");
        assert_eq!(lines[1].1, "Dolby Digital Plus, 5.1, 48 kHz");
        assert_eq!(lines[2].1, "…, 1.2 s ahead");
        (stats.read, stats.drops) = (3_000_000, 1);
        assert_eq!(at(500, stats), lines);
        let lines = at(2000, stats);
        assert_eq!((lines[2].1.as_str(), lines[3].1.as_str()), ("8.0 Mb/s, 1.2 s ahead", "12,345 shown, 0 dropped"));
        assert_eq!(
            (lines[4].1.as_str(), lines[5].1.as_str()),
            ("lost once, 0 packets missing", "1884×1060, 88 MB used")
        );
        // The next channel.
        stats.read = 5;
        assert!(at(3000, stats)[2].1.starts_with('…'));
    }
}
