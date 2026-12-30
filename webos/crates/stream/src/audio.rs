//! Reads what a sound track is from its first frame.

use crate::bits::Bits;
use crate::latm::{self, Latm};
use crate::ts::Codec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    pub channels: u8,
    /// Samples a second.
    pub rate: u32,
}

const DOLBY_RATES: [u32; 3] = [48_000, 44_100, 32_000];
/// Channels for each of Dolby's layouts, before the bass channel.
const DOLBY_CHANNELS: [u8; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

pub fn describe(codec: Codec, data: &[u8]) -> Option<Sound> {
    (0..data.len().saturating_sub(8)).find_map(|at| {
        let frame = &data[at..];
        match codec {
            Codec::Ac3 if frame[..2] == [0x0B, 0x77] => ac3(frame),
            Codec::Eac3 if frame[..2] == [0x0B, 0x77] => eac3(frame),
            // With another after it, as so little marks the start of one.
            Codec::Aac | Codec::MpegAudio | Codec::AacLatm => {
                let length = length(codec, frame)?;
                let next = frame.get(length..)?;
                if !next.is_empty() && self::length(codec, next).is_none() {
                    return None;
                }
                match codec {
                    Codec::Aac => adts(frame),
                    Codec::AacLatm => adts(Latm::default().unwrap(&frame[..length])?.first()?),
                    _ => mpeg_frame(frame).map(|f| f.sound),
                }
            }
            _ => None,
        }
    })
}

/// What a sound track really is, for one that isn't what the stream says. Three frames in a row have to
/// be of the same kind, as any one could be chance.
pub fn recognise(data: &[u8]) -> Option<(Codec, Sound)> {
    [Codec::Aac, Codec::AacLatm, Codec::MpegAudio].into_iter().find_map(|codec| {
        let next = |at: usize| Some(at + length(codec, data.get(at..)?)?);
        (0..data.len()).filter(|at| next(*at).and_then(next).and_then(next).is_some()).find_map(|at| {
            // The first of them may not say what it is.
            Some((codec, describe(codec, &data[at..])?))
        })
    })
}

/// The length of a frame with its header, if one starts here.
fn length(codec: Codec, frame: &[u8]) -> Option<usize> {
    match codec {
        Codec::Aac => {
            let [0xFF, b, _, d, e, f, ..] = *frame else { return None };
            let length = usize::from(d & 3) << 11 | usize::from(e) << 3 | usize::from(f >> 5);
            (b & 0xF6 == 0xF0 && length > 7).then_some(length)
        }
        Codec::AacLatm => latm::length(frame),
        Codec::MpegAudio => mpeg_frame(frame).map(|f| f.length),
        _ => None,
    }
}

fn adts(frame: &[u8]) -> Option<Sound> {
    const RATES: [u32; 13] =
        [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
    let rate = *RATES.get(usize::from(frame[2] >> 2 & 0x0F))?;
    let channels = match (frame[2] & 1) << 2 | frame[3] >> 6 {
        // Described inside the sound instead, which is nearly always stereo.
        0 => 2,
        7 => 8,
        n => n,
    };
    Some(Sound { channels, rate })
}

fn ac3(frame: &[u8]) -> Option<Sound> {
    let mut bits = Bits::new(&frame[4..]);
    let rate = *DOLBY_RATES.get(bits.take(2)? as usize)?;
    bits.skip(6 + 5 + 3)?;
    let layout = bits.take(3)?;
    if layout & 1 == 1 && layout != 1 {
        bits.skip(2)?;
    }
    if layout & 4 != 0 {
        bits.skip(2)?;
    }
    if layout == 2 {
        bits.skip(2)?;
    }
    Some(Sound { channels: DOLBY_CHANNELS[layout as usize] + u8::from(bits.bit()?), rate })
}

fn eac3(frame: &[u8]) -> Option<Sound> {
    let mut bits = Bits::new(&frame[2..]);
    bits.skip(2 + 3 + 11)?;
    let rate = match bits.take(2)? {
        3 => DOLBY_RATES.get(bits.take(2)? as usize)? / 2,
        n => {
            bits.skip(2)?;
            DOLBY_RATES[n as usize]
        }
    };
    let layout = bits.take(3)?;
    Some(Sound { channels: DOLBY_CHANNELS[layout as usize] + u8::from(bits.bit()?), rate })
}

/// One frame of MPEG sound.
pub struct MpegFrame {
    pub sound: Sound,
    /// In bytes, with its header.
    pub length: usize,
    /// For each channel.
    pub samples: usize,
}

/// Reads the header of a frame of MPEG sound, Layer I, II or III.
pub fn mpeg_frame(data: &[u8]) -> Option<MpegFrame> {
    // In thousands of bits a second.
    const RATES: [[usize; 14]; 5] = [
        [32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448],
        [32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384],
        [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
        [32, 48, 56, 64, 80, 96, 112, 128, 144, 160, 176, 192, 224, 256],
        [8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
    ];
    let [0xFF, b, c, d, ..] = *data else { return None };
    if b & 0xE0 != 0xE0 {
        return None;
    }
    // Which halving of the sample rate it has, and which layer it is.
    let halved = match b >> 3 & 3 {
        3 => 0,
        2 => 1,
        0 => 2,
        _ => return None,
    };
    let layer = 4 - usize::from(b >> 1 & 3);
    let table = match (halved, layer) {
        (_, 4) => return None,
        (0, _) => layer - 1,
        (_, 1) => 3,
        _ => 4,
    };
    let bits = *RATES[table].get(usize::from(c >> 4).checked_sub(1)?)? * 1000;
    let rate = *[44_100, 48_000, 32_000].get(usize::from(c >> 2 & 3))? >> halved;
    let (padding, samples) = (usize::from(c >> 1 & 1), [384, 1152, if halved > 0 { 576 } else { 1152 }][layer - 1]);
    let length = if layer == 1 { (12 * bits / rate + padding) * 4 } else { samples / 8 * bits / rate + padding };
    let sound = Sound { channels: if d >> 6 == 3 { 1 } else { 2 }, rate: rate as u32 };
    Some(MpegFrame { sound, length, samples })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg_headers_give_the_length_of_a_frame() {
        let read = |header: [u8; 4]| mpeg_frame(&header).map(|f| (f.sound.channels, f.sound.rate, f.length, f.samples));
        // Layer II at 192 and 256 kb/s and 48 kHz, as broadcast; Layer III at 128 kb/s and 44.1 kHz.
        assert_eq!(read([0xFF, 0xFD, 0xA4, 0x00]), Some((2, 48_000, 576, 1152)));
        assert_eq!(read([0xFF, 0xFC, 0xC4, 0xC0]), Some((1, 48_000, 768, 1152)));
        assert_eq!(read([0xFF, 0xFB, 0x92, 0x64]), Some((2, 44_100, 418, 1152)));
        // At half the sample rate.
        assert_eq!(read([0xFF, 0xF3, 0x84, 0x64]), Some((2, 24_000, 192, 576)));
        for wrong in [
            [0xFF, 0xFD, 0xF4, 0],
            [0xFF, 0xFD, 0x04, 0],
            [0xFF, 0xFD, 0xAC, 0],
            [0xFF, 0xF9, 0xA4, 0],
            [0xFF, 0x1D, 0xA4, 0],
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }
}
