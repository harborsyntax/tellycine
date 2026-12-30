//! Which of a channel's sound tracks to play, and turning MPEG sound into plain samples, as the TV's
//! decoder doesn't take it.

use nanomp3_core::{Decoder, MAX_SAMPLES_PER_FRAME};
use stream::audio::{Sound, mpeg_frame};
use stream::ts::{Codec, Track};

pub fn can_play(codec: Codec) -> bool {
    matches!(codec, Codec::Aac | Codec::Ac3 | Codec::Eac3 | Codec::MpegAudio)
}

/// A track in a few words, to find it again another time.
pub fn key(track: &Track) -> String {
    format!("{} {} {:?}", track.pid, track.language.as_deref().unwrap_or("-"), track.codec)
}

/// Which track to play: the one that was chosen or the most like it, or else the first that isn't for
/// people who can't see the picture.
pub fn pick<'a>(tracks: &'a [Track], chosen: Option<&str>) -> Option<&'a Track> {
    let mut can: Vec<&Track> = tracks.iter().filter(|t| can_play(t.codec)).collect();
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

/// Makes 16-bit samples of MPEG sound.
pub struct Mpeg {
    decoder: Decoder,
    /// What the decoder's been told to expect.
    sound: Sound,
    /// The start of a frame that hasn't all come yet.
    rest: Vec<u8>,
    /// When the next frame's for, in nanoseconds.
    next: i64,
    /// A time that's been given, for the first frame to start this far into what's to come.
    given: Option<(usize, i64)>,
    samples: Vec<i16>,
}

impl Mpeg {
    pub fn new(sound: Sound) -> Mpeg {
        Mpeg {
            decoder: Decoder::new(),
            sound,
            rest: Vec::new(),
            next: 0,
            given: None,
            samples: vec![0; MAX_SAMPLES_PER_FRAME],
        }
    }

    /// Takes a packet, whose time is that of the first frame to start in it. Gives each frame's samples,
    /// and when they're for.
    pub fn decode(&mut self, time: Option<i64>, data: &[u8]) -> Vec<(i64, Vec<u8>)> {
        let mut out = Vec::new();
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
            let Some(frame) = mpeg_frame(&all[at..]) else {
                at += 1;
                continue;
            };
            if at + frame.length > all.len() {
                break;
            }
            let (_, decoded) = self.decoder.decode(&all[at..at + frame.length], &mut self.samples);
            if let Ok(info) = decoded
                && info.sample_rate == self.sound.rate
            {
                let channels = usize::from(info.channels.num());
                let samples = &self.samples[..info.samples_produced * channels];
                out.push((self.next, bytes(samples, channels, usize::from(self.sound.channels))));
            }
            self.next += frame.samples as i64 * 1_000_000_000 / i64::from(frame.sound.rate);
            at += frame.length;
        }
        self.given = self.given.map(|(from, time)| (from - at, time));
        self.rest = all[at..].to_vec();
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
        assert_eq!(pick(&tracks, None).unwrap().pid, 259);
        assert_eq!(pick(&tracks[..3], None).unwrap().pid, 258);
        assert_eq!(pick(&tracks[..2], None), None);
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

    #[test]
    fn frames_can_arrive_in_pieces() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../stream/tests/data/h264-1080i-mp2.ts");
        let sound: Vec<u8> = stream::ts::Demuxer::default()
            .feed(&std::fs::read(file).unwrap())
            .into_iter()
            .filter_map(|item| if let stream::ts::Item::Packet(p) = item { Some(p) } else { None })
            .filter(|p| p.pid == 257)
            .flat_map(|p| p.data)
            .collect();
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
