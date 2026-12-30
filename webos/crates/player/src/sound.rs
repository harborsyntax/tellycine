//! Which of a channel's sound tracks to play, working out what they really are, and changing the kinds
//! that the TV's decoder doesn't take.

use nanomp3_core::{Decoder, MAX_SAMPLES_PER_FRAME};
use std::cmp::Reverse;
use std::collections::HashMap;
use stream::audio::{self, Sound, mpeg_frame};
use stream::latm::{self, Latm};
use stream::ts::{Codec, Track};

/// A track in a few words, to find it again another time.
pub fn key(track: &Track) -> String {
    format!("{} {} {:?}", track.pid, track.language.as_deref().unwrap_or("-"), track.codec)
}

/// Which track to play: the one that was chosen or the most like it, or else the first that isn't for
/// people who can't see the picture.
pub fn pick<'a>(tracks: &'a [Track], chosen: Option<&str>) -> Option<&'a Track> {
    let mut can: Vec<&Track> = tracks.iter().filter(|t| !t.codec.is_video()).collect();
    can.sort_by_key(|t| t.described);
    let Some(chosen) = chosen else { return can.first().copied() };
    let words = |key: &str| key.split(' ').map(str::to_owned).collect::<Vec<_>>();
    let chosen = words(chosen);
    let alike = |track: &Track| {
        let same: Vec<bool> = words(&key(track)).iter().zip(&chosen).map(|(a, b)| a == b).collect();
        match same[..] {
            [true, true, true] => 0,
            [_, true, true] => 1,
            [_, true, _] => 2,
            _ => 3,
        }
    };
    can.into_iter().min_by_key(|track| alike(track))
}

/// Listens to a track until it's known what it is.
pub struct Listener {
    /// What the stream says it is.
    codec: Codec,
    /// The latest of it.
    data: Vec<u8>,
    packets: usize,
    bytes: usize,
    /// How the first packets start.
    starts: Vec<String>,
}

impl Listener {
    /// How much to look through for frames in a row.
    const ENOUGH: usize = 16 * 1024;

    pub fn new(codec: Codec) -> Listener {
        Listener { codec, data: Vec::new(), packets: 0, bytes: 0, starts: Vec::new() }
    }

    /// Takes a packet, and says what the track is once it's clear, which may not be what the stream says.
    pub fn hear(&mut self, data: &[u8]) -> Option<(Codec, Sound)> {
        self.packets += 1;
        self.bytes += data.len();
        if self.starts.len() < 3 {
            self.starts.push(data.iter().take(12).map(|byte| format!("{byte:02x}")).collect());
        }
        if let Some(sound) = audio::describe(self.codec, data) {
            return Some((self.codec, sound));
        }
        self.data.extend_from_slice(data);
        self.data.drain(..self.data.len().saturating_sub(Self::ENOUGH));
        audio::recognise(&self.data)
    }

    /// What came, for the log.
    pub fn text(&self) -> String {
        if self.packets == 0 {
            return "none came".into();
        }
        // Whatever marks the start of its frames turns up far more than chance.
        let mut pairs = HashMap::<_, usize>::new();
        self.data.windows(2).for_each(|pair| *pairs.entry(pair).or_default() += 1);
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_by_key(|(pair, count)| (Reverse(*count), *pair));
        let common: Vec<_> =
            pairs.iter().take(6).map(|(p, count)| format!("{:02x}{:02x} x{count}", p[0], p[1])).collect();
        let (packets, bytes, starts) = (self.packets, self.bytes, self.starts.join(", "));
        let common = common.join(", ");
        format!("{packets} packets of {bytes} bytes that aren't known, starting {starts}, and most often {common}")
    }
}

/// Splits sound into frames, however it arrives, and keeps their times.
#[derive(Default)]
struct Frames {
    /// The start of a frame that hasn't all come yet.
    rest: Vec<u8>,
    /// When the next frame's for, in nanoseconds.
    next: i64,
    /// A time that's been given, for the first frame to start this far into what's to come.
    given: Option<(usize, i64)>,
}

impl Frames {
    /// Takes a packet, whose time is that of the first frame to start in it. `length` is a frame's length
    /// if one starts there, and `each` takes a frame and its time, and gives how long it lasts.
    fn take(
        &mut self,
        time: Option<i64>,
        data: &[u8],
        length: impl Fn(&[u8]) -> Option<usize>,
        mut each: impl FnMut(i64, &[u8]) -> i64,
    ) {
        self.given = time.map(|time| (self.rest.len(), time)).or(self.given);
        self.rest.extend_from_slice(data);
        let all = std::mem::take(&mut self.rest);
        let mut at = 0;
        loop {
            if let Some((_, time)) = self.given.filter(|(from, _)| at >= *from) {
                (self.next, self.given) = (time, None);
            }
            if at + 4 > all.len() {
                break;
            }
            let Some(length) = length(&all[at..]) else {
                at += 1;
                continue;
            };
            let Some(frame) = all.get(at..at + length) else { break };
            self.next += each(self.next, frame);
            at += length;
        }
        self.given = self.given.map(|(from, time)| (from - at, time));
        self.rest = all[at..].to_vec();
    }
}

fn lasting(samples: usize, rate: u32) -> i64 {
    samples as i64 * 1_000_000_000 / i64::from(rate)
}

/// Changes sound into something the TV's decoder takes, if it has to be. Each packet that comes out goes
/// with the time it's for.
pub enum Change {
    Mpeg(Box<Mpeg>),
    Unwrap(Unwrap),
}

impl Change {
    pub fn of(codec: Codec, sound: Sound) -> Option<Change> {
        match codec {
            Codec::MpegAudio => Some(Change::Mpeg(Box::new(Mpeg::new(sound)))),
            Codec::AacLatm => Some(Change::Unwrap(Unwrap::new(sound))),
            _ => None,
        }
    }

    pub fn take(&mut self, time: Option<i64>, data: &[u8]) -> Vec<(i64, Vec<u8>)> {
        match self {
            Change::Mpeg(mpeg) => mpeg.decode(time, data),
            Change::Unwrap(unwrap) => unwrap.take(time, data),
        }
    }
}

/// Takes AAC out of its broadcast wrapper.
pub struct Unwrap {
    latm: Latm,
    sound: Sound,
    frames: Frames,
}

impl Unwrap {
    fn new(sound: Sound) -> Unwrap {
        Unwrap { latm: Latm::default(), sound, frames: Frames::default() }
    }

    fn take(&mut self, time: Option<i64>, data: &[u8]) -> Vec<(i64, Vec<u8>)> {
        let mut out = Vec::new();
        // With another after it if that's here, as the start of one could be chance.
        let length = |data: &[u8]| {
            let length = latm::length(data)?;
            let next = data.get(length..).filter(|next| next.len() >= 3);
            next.is_none_or(|next| latm::length(next).is_some()).then_some(length)
        };
        let lasts = lasting(1024, self.sound.rate);
        self.frames.take(time, data, length, |time, frame| {
            let frames = self.latm.unwrap(frame).unwrap_or_default();
            let count = frames.len().max(1) as i64;
            out.extend((0..).map(|i| time + i * lasts).zip(frames));
            count * lasts
        });
        out
    }
}

/// Makes 16-bit samples of MPEG sound.
pub struct Mpeg {
    decoder: Decoder,
    /// What the decoder's been told to expect.
    sound: Sound,
    frames: Frames,
    samples: Vec<i16>,
}

impl Mpeg {
    fn new(sound: Sound) -> Mpeg {
        Mpeg { decoder: Decoder::new(), sound, frames: Frames::default(), samples: vec![0; MAX_SAMPLES_PER_FRAME] }
    }

    fn decode(&mut self, time: Option<i64>, data: &[u8]) -> Vec<(i64, Vec<u8>)> {
        let mut out = Vec::new();
        self.frames.take(
            time,
            data,
            |data| mpeg_frame(data).map(|f| f.length),
            |time, frame| {
                let (_, decoded) = self.decoder.decode(frame, &mut self.samples);
                if let Ok(info) = decoded
                    && info.sample_rate == self.sound.rate
                {
                    let channels = usize::from(info.channels.num());
                    let samples = &self.samples[..info.samples_produced * channels];
                    out.push((time, bytes(samples, channels, usize::from(self.sound.channels))));
                }
                mpeg_frame(frame).map_or(0, |f| lasting(f.samples, f.sound.rate))
            },
        );
        out
    }
}

/// Samples as the TV takes them, with as many channels as it was told of.
fn bytes(samples: &[i16], channels: usize, wanted: usize) -> Vec<u8> {
    let each = |frame: &[i16]| -> Vec<i16> {
        if channels == wanted {
            frame.to_vec()
        } else if wanted == 1 {
            vec![(frame.iter().map(|s| i32::from(*s)).sum::<i32>() / channels as i32) as i16]
        } else {
            vec![frame[0]; wanted]
        }
    };
    samples.chunks_exact(channels).flat_map(each).flat_map(i16::to_le_bytes).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(pid: u16, codec: Codec, language: &str, described: bool) -> Track {
        Track { pid, codec, language: Some(language.into()), described }
    }

    #[test]
    fn the_first_track_that_can_be_played_is_unless_its_a_description() {
        let tracks = [
            track(256, Codec::H264, "eng", false),
            track(257, Codec::AacLatm, "eng", false),
            track(258, Codec::Aac, "eng", true),
            track(259, Codec::Ac3, "eng", false),
        ];
        assert_eq!(pick(&tracks, None).unwrap().pid, 257);
        assert_eq!(pick(&tracks[2..], None).unwrap().pid, 259);
        assert_eq!(pick(&tracks[2..3], None).unwrap().pid, 258);
        assert_eq!(pick(&tracks[..1], None), None);
    }

    #[test]
    fn a_choice_is_found_again_or_the_most_like_it() {
        let tracks = [
            track(1, Codec::Aac, "eng", false),
            track(2, Codec::Ac3, "eng", false),
            track(3, Codec::Aac, "fra", false),
        ];
        for track in &tracks {
            assert_eq!(pick(&tracks, Some(&key(track))), Some(track));
        }
        let found = |chosen| pick(&tracks, Some(chosen)).unwrap().pid;
        assert_eq!((found("9 eng Ac3"), found("9 fra Eac3"), found("9 deu Aac"), found("")), (2, 3, 1, 1));
    }

    /// The sound in one of the short real streams, all together.
    fn sound_of(name: &str) -> Vec<u8> {
        let file = format!("{}/../stream/tests/data/{name}.ts", env!("CARGO_MANIFEST_DIR"));
        stream::ts::Demuxer::default()
            .feed(&std::fs::read(file).unwrap())
            .into_iter()
            .filter_map(|item| if let stream::ts::Item::Packet(p) = item { Some(p) } else { None })
            .filter(|p| p.pid == 257)
            .flat_map(|p| p.data)
            .collect()
    }

    #[test]
    fn a_track_is_known_by_what_it_is_not_what_its_called() {
        let stereo = Sound { channels: 2, rate: 48_000 };
        // Joined partway through a frame, in packets that take no notice of where frames start.
        let hear = |name, called| {
            let mut listener = Listener::new(called);
            let heard = sound_of(name)[50..].chunks(1000).find_map(|data| listener.hear(data));
            (heard, listener.packets)
        };
        assert_eq!(hear("h264-latm", Codec::Aac).0, Some((Codec::AacLatm, stereo)));
        assert_eq!(hear("h264-latm", Codec::AacLatm).0, Some((Codec::AacLatm, stereo)));
        assert_eq!(hear("h264-1080i-mp2", Codec::Aac).0, Some((Codec::MpegAudio, stereo)));
        assert_eq!(hear("h264-5s-aac", Codec::AacLatm).0, Some((Codec::Aac, stereo)));
        assert_eq!(hear("h264-5s-aac", Codec::Aac), (Some((Codec::Aac, stereo)), 1));
        let mut listener = Listener::new(Codec::Aac);
        // Something like noise, the same each time.
        let next = |n: &u32| Some(n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223));
        let noise: Vec<u8> = std::iter::successors(Some(1), next).take(40_000).map(|n| (n >> 24) as u8).collect();
        assert!(noise.chunks(1000).all(|data| listener.hear(data).is_none()));
        assert_eq!(listener.data.len(), Listener::ENOUGH);
        assert!(listener.text().starts_with("40 packets of 40000 bytes that aren't known, starting "));
        let mut listener = Listener::new(Codec::Aac);
        listener.data = noise.chunks(500).take(20).flat_map(|data| [&[0x0B, 0x77], data].concat()).collect();
        listener.packets = 1;
        assert!(listener.text().contains("most often 0b77 x20, "), "{}", listener.text());
    }

    #[test]
    fn wrapped_sound_is_unwrapped_however_it_arrives() {
        let sound = sound_of("h264-latm");
        let unwrap = |piece: usize| -> Vec<(i64, Vec<u8>)> {
            let mut change = Change::of(Codec::AacLatm, Sound { channels: 2, rate: 48_000 }).unwrap();
            sound.chunks(piece).enumerate().flat_map(|(i, data)| change.take((i == 0).then_some(5), data)).collect()
        };
        let whole = unwrap(sound.len());
        // 1.4 seconds, and the frame that AAC starts with.
        assert_eq!((whole.len(), whole[0].0, whole[3].0), (67, 5, 5 + 3 * 21_333_333));
        for (_, frame) in &whole {
            assert_eq!(audio::describe(Codec::Aac, frame), Some(Sound { channels: 2, rate: 48_000 }));
        }
        assert!(unwrap(100) == whole && unwrap(777) == whole);
        if let Ok(file) = std::env::var("KEEP_AAC") {
            std::fs::write(file, whole.iter().flat_map(|(_, frame)| frame.clone()).collect::<Vec<_>>()).unwrap();
        }
    }

    #[test]
    fn frames_can_arrive_in_pieces() {
        let sound = sound_of("h264-1080i-mp2");
        let decode = |piece: usize| -> Vec<(i64, Vec<u8>)> {
            let mut mpeg = Mpeg::new(Sound { channels: 2, rate: 48_000 });
            sound.chunks(piece).enumerate().flat_map(|(i, data)| mpeg.decode((i == 0).then_some(5), data)).collect()
        };
        let whole = decode(sound.len());
        assert_eq!((whole.len(), whole[1].0, whole[1].1.len()), (17, 24_000_005, 1152 * 4));
        assert!(decode(100) == whole);
        // A time is for the first frame that starts with it, not one that was under way.
        let mut mpeg = Mpeg::new(Sound { channels: 2, rate: 48_000 });
        assert!(mpeg.decode(Some(0), &sound[..100]).is_empty());
        let times: Vec<i64> = mpeg.decode(Some(70), &sound[100..]).iter().map(|(time, _)| *time).collect();
        assert_eq!(times[..3], [0, 70, 24_000_070]);
    }

    #[test]
    fn mono_and_stereo_become_what_was_expected() {
        let read = |bytes: Vec<u8>| -> Vec<i16> { bytes.chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() };
        assert_eq!(read(bytes(&[1, -2, 3, 4], 2, 2)), [1, -2, 3, 4]);
        assert_eq!(read(bytes(&[1, -2], 1, 2)), [1, 1, -2, -2]);
        assert_eq!(read(bytes(&[10, 20, -4, -6], 2, 1)), [15, -5]);
    }
}
