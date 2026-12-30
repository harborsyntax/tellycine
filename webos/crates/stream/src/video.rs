//! Reads what a video track is from its sequence header: size, frame rate, interlacing and HDR.

use crate::bits::Bits;
use crate::ts::Codec;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    /// 16 is HDR10's, 18 is HLG's.
    pub transfer: u8,
    pub matrix: u8,
    pub full_range: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Frames, as so many every so many seconds.
    pub rate: Option<(u32, u32)>,
    /// The stream may hold half-pictures, so the TV has to put them together.
    pub interlaced: bool,
    pub colour: Option<Colour>,
}

/// What an HDR10 stream says of the screen it was made on, in the units it's sent in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mastering {
    /// Green, blue then red, each across and up.
    pub primaries: [(u16, u16); 3],
    pub white: (u16, u16),
    pub brightest: u32,
    pub darkest: u32,
    pub brightest_content: u16,
    pub brightest_average: u16,
}

/// The parts of a picture's data, without the start codes between them.
fn units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 < data.len() {
        if data[at..at + 3] == [0, 0, 1] {
            starts.push(at + 3);
            at += 3;
        } else {
            at += 1;
        }
    }
    let ends: Vec<usize> = starts.iter().skip(1).map(|s| s - 3).chain([data.len()]).collect();
    starts.into_iter().zip(ends).map(|(from, to)| &data[from..to]).filter(|unit| !unit.is_empty()).collect()
}

/// Takes out the bytes video adds to keep start codes out of its headers.
fn plain(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for byte in unit {
        if zeros >= 2 && *byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if *byte == 0 { zeros + 1 } else { 0 };
        out.push(*byte);
    }
    out
}

/// What a picture's coded with, as streams can say H264 when it's MPEG-2. Every MPEG-2 picture has one of
/// these parts, and H264 and HEVC never do.
fn coding(says: Codec, units: &[&[u8]]) -> Codec {
    if units.iter().any(|unit| matches!(unit[0], 0xB3 | 0xB5 | 0xB8)) { Codec::Mpeg2 } else { says }
}

/// The same, from a picture's data.
pub fn really(says: Codec, data: &[u8]) -> Codec {
    coding(says, &units(data))
}

/// What the picture is, if playing can start with it: it carries its own sequence header, as every
/// complete picture in a broadcast does.
pub fn start(says: Codec, data: &[u8]) -> Option<Picture> {
    let units = units(data);
    let codec = coding(says, &units);
    units.iter().find_map(|unit| match codec {
        Codec::H264 if unit[0] & 0x1F == 7 => h264(&plain(&unit[1..])),
        Codec::Hevc if unit[0] >> 1 & 0x3F == 33 => hevc(&plain(unit.get(2..)?)),
        Codec::Mpeg2 if unit[0] == 0xB3 => mpeg2(data, &unit[1..]),
        _ => None,
    })
}

fn mpeg2(data: &[u8], unit: &[u8]) -> Option<Picture> {
    const RATES: [(u32, u32); 8] =
        [(24_000, 1001), (24, 1), (25, 1), (30_000, 1001), (30, 1), (50, 1), (60_000, 1001), (60, 1)];
    let mut bits = Bits::new(unit);
    let (width, height) = (bits.take(12)?, bits.take(12)?);
    bits.skip(4)?;
    let rate = RATES.get((bits.take(4)? as usize).wrapping_sub(1)).copied();
    // The extension after it says whether every frame is whole.
    let extension = units(data).into_iter().find(|u| u.len() > 2 && u[0] == 0xB5 && u[1] >> 4 == 1);
    Some(Picture { width, height, rate, interlaced: extension.is_some_and(|u| u[2] & 0x08 == 0), colour: None })
}

fn colour(bits: &mut Bits) -> Option<Option<Colour>> {
    bits.skip(3)?;
    let full_range = bits.bit()?;
    if !bits.bit()? {
        return Some(None);
    }
    let (primaries, transfer, matrix) = (bits.take(8)? as u8, bits.take(8)? as u8, bits.take(8)? as u8);
    Some(Some(Colour { primaries, transfer, matrix, full_range }))
}

fn aspect(bits: &mut Bits) -> Option<()> {
    if bits.bit()? && bits.take(8)? == 255 {
        bits.skip(32)?;
    }
    Some(())
}

fn h264(data: &[u8]) -> Option<Picture> {
    let mut bits = Bits::new(data);
    let profile = bits.take(8)?;
    bits.skip(16)?;
    bits.number()?;
    let mut chroma = 1;
    if [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135].contains(&profile) {
        chroma = bits.number()?;
        if chroma == 3 {
            bits.skip(1)?;
        }
        bits.number()?;
        bits.number()?;
        bits.skip(1)?;
        if bits.bit()? {
            for list in 0..if chroma == 3 { 12 } else { 8 } {
                if bits.bit()? {
                    let (mut last, mut next) = (8, 8);
                    for _ in 0..if list < 6 { 16 } else { 64 } {
                        if next != 0 {
                            next = (last + bits.signed()? + 256) % 256;
                        }
                        last = if next == 0 { last } else { next };
                    }
                }
            }
        }
    }
    bits.number()?;
    match bits.number()? {
        0 => {
            bits.number()?;
        }
        1 => {
            bits.skip(1)?;
            bits.signed()?;
            bits.signed()?;
            for _ in 0..bits.number()? {
                bits.signed()?;
            }
        }
        _ => {}
    }
    bits.number()?;
    bits.skip(1)?;
    let (across, down) = (bits.number()? + 1, bits.number()? + 1);
    let whole = bits.bit()?;
    if !whole {
        bits.skip(1)?;
    }
    bits.skip(1)?;
    let fields = if whole { 1 } else { 2 };
    let (mut width, mut height) = (across * 16, down * 16 * fields);
    if bits.bit()? {
        let (x, y) = (if matches!(chroma, 1 | 2) { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 } * fields);
        width = width.checked_sub((bits.number()? + bits.number()?).checked_mul(x)?)?;
        height = height.checked_sub((bits.number()? + bits.number()?).checked_mul(y)?)?;
    }
    let mut picture = Picture { width, height, rate: None, interlaced: !whole, colour: None };
    // What follows is optional, so a header that ends early still gives a size.
    let _ = (|| {
        if !bits.bit()? {
            return None;
        }
        aspect(&mut bits)?;
        if bits.bit()? {
            bits.skip(1)?;
        }
        if bits.bit()? {
            picture.colour = colour(&mut bits)?;
        }
        if bits.bit()? {
            bits.number()?;
            bits.number()?;
        }
        if bits.bit()? {
            let (tick, scale) = (bits.take(32)?, bits.take(32)?);
            // Counted in half-pictures.
            picture.rate = (tick > 0 && scale > 0).then_some((scale, tick.checked_mul(2)?));
        }
        Some(())
    })();
    Some(picture)
}

fn hevc(data: &[u8]) -> Option<Picture> {
    let mut bits = Bits::new(data);
    bits.skip(4)?;
    let layers = bits.take(3)?;
    bits.skip(1 + 88 + 8)?;
    let present: Vec<(bool, bool)> = (0..layers).map(|_| Some((bits.bit()?, bits.bit()?))).collect::<Option<_>>()?;
    if layers > 0 {
        bits.skip((8 - layers as usize) * 2)?;
    }
    for (profile, level) in present {
        bits.skip(if profile { 88 } else { 0 } + if level { 8 } else { 0 })?;
    }
    bits.number()?;
    let chroma = bits.number()?;
    if chroma == 3 {
        bits.skip(1)?;
    }
    let (mut width, mut height) = (bits.number()?, bits.number()?);
    if bits.bit()? {
        let (x, y) = (if matches!(chroma, 1 | 2) { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 });
        width = width.checked_sub((bits.number()? + bits.number()?).checked_mul(x)?)?;
        height = height.checked_sub((bits.number()? + bits.number()?).checked_mul(y)?)?;
    }
    let mut picture = Picture { width, height, rate: None, interlaced: false, colour: None };
    let _ = hevc_rest(&mut bits, layers, &mut picture);
    Some(picture)
}

/// The way through an HEVC header to its colours and frame rate, which come last.
fn hevc_rest(bits: &mut Bits, layers: u32, picture: &mut Picture) -> Option<()> {
    bits.number()?;
    bits.number()?;
    let order_bits = bits.number()? + 4;
    for _ in if bits.bit()? { 0 } else { layers }..=layers {
        bits.numbers(3)?;
    }
    for _ in 0..6 {
        bits.number()?;
    }
    if bits.bit()? && bits.bit()? {
        for size in 0..4 {
            for _ in 0..if size == 3 { 2 } else { 6 } {
                if !bits.bit()? {
                    bits.number()?;
                    continue;
                }
                if size > 1 {
                    bits.signed()?;
                }
                for _ in 0..64.min(1 << (4 + (size << 1))) {
                    bits.signed()?;
                }
            }
        }
    }
    bits.skip(2)?;
    if bits.bit()? {
        bits.skip(8)?;
        bits.numbers(2)?;
        bits.skip(1)?;
    }
    let sets = bits.number()?;
    let mut last = 0;
    for set in 0..sets.min(64) {
        last = if set > 0 && bits.bit()? {
            bits.skip(1)?;
            bits.number()?;
            let mut count = 0;
            for _ in 0..=last {
                count += u32::from(bits.bit()? || bits.bit()?);
            }
            count
        } else {
            let count = bits.number()? + bits.number()?;
            for _ in 0..count.min(32) {
                bits.number()?;
                bits.skip(1)?;
            }
            count
        };
    }
    if bits.bit()? {
        for _ in 0..bits.number()? {
            bits.skip(order_bits as usize + 1)?;
        }
    }
    bits.skip(2)?;
    if !bits.bit()? {
        return None;
    }
    aspect(bits)?;
    if bits.bit()? {
        bits.skip(1)?;
    }
    if bits.bit()? {
        picture.colour = colour(bits)?;
    }
    if bits.bit()? {
        bits.numbers(2)?;
    }
    bits.skip(1)?;
    picture.interlaced = bits.bit()?;
    bits.skip(1)?;
    if bits.bit()? {
        bits.numbers(4)?;
    }
    if bits.bit()? {
        let (tick, scale) = (bits.take(32)?, bits.take(32)?);
        picture.rate = (tick > 0 && scale > 0).then_some((scale, tick));
    }
    Some(())
}

/// The mastering details in a picture of an HDR10 HEVC stream. Not every picture has them.
pub fn mastering(data: &[u8]) -> Option<Mastering> {
    let mut out = Mastering::default();
    let mut found = false;
    for unit in units(data).into_iter().filter(|u| u[0] >> 1 & 0x3F == 39 && u.len() > 2) {
        let message = plain(&unit[2..]);
        let mut rest = &message[..];
        while rest.len() > 2 {
            let mut long = |total: &mut usize| {
                while let [byte, more @ ..] = rest {
                    *total += usize::from(*byte);
                    rest = more;
                    if *byte != 255 {
                        break;
                    }
                }
            };
            let (mut kind, mut length) = (0, 0);
            long(&mut kind);
            long(&mut length);
            let Some(body) = rest.get(..length) else { break };
            rest = &rest[length..];
            let two = |at: usize| u16::from_be_bytes([body[at], body[at + 1]]);
            let four = |at: usize| u32::from(two(at)) << 16 | u32::from(two(at + 2));
            if kind == 137 && length >= 24 {
                out.primaries = [(two(0), two(2)), (two(4), two(6)), (two(8), two(10))];
                out.white = (two(12), two(14));
                (out.brightest, out.darkest) = (four(16), four(20));
                found = true;
            } else if kind == 144 && length >= 4 {
                (out.brightest_content, out.brightest_average) = (two(0), two(2));
            }
        }
    }
    found.then_some(out)
}
