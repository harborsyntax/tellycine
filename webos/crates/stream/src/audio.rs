//! Reads what a sound track is from its first frame.

use crate::bits::Bits;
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
            Codec::Aac if frame[0] == 0xFF && frame[1] & 0xF6 == 0xF0 => adts(frame),
            Codec::Ac3 if frame[..2] == [0x0B, 0x77] => ac3(frame),
            Codec::Eac3 if frame[..2] == [0x0B, 0x77] => eac3(frame),
            _ => None,
        }
    })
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
