//! AAC in the wrapper that many broadcasts use, LATM, which the TV's decoder doesn't take. The sound
//! inside is the same, so it's put in the plain wrapper, ADTS, instead.

use crate::bits::Bits;

/// The length of a wrapped frame with its header, if one starts here.
pub fn length(data: &[u8]) -> Option<usize> {
    let [0x56, b, c, ..] = *data else { return None };
    (b & 0xE0 == 0xE0).then(|| 3 + (usize::from(b & 0x1F) << 8 | usize::from(c)))
}

/// What's in the frames, which isn't said in all of them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Config {
    /// The sample rate, by its place in the standard's list.
    rate: u8,
    channels: u8,
    /// How many of AAC's own frames are in each of the wrapper's.
    each: usize,
}

#[derive(Default)]
pub struct Latm(Option<Config>);

impl Latm {
    /// The frames of plain AAC in a wrapped one. `None` if it's not known yet what they are, or if they
    /// aren't of the usual kind.
    pub fn unwrap(&mut self, frame: &[u8]) -> Option<Vec<Vec<u8>>> {
        let mut bits = Bits::new(frame.get(3..)?);
        if !bits.bit()? {
            self.0 = config(&mut bits);
        }
        let config = self.0?;
        (0..config.each)
            .map(|_| {
                let mut length = 0;
                loop {
                    let more = bits.take(8)?;
                    length += more as usize;
                    if more < 255 {
                        break;
                    }
                }
                let sound = (0..length).map(|_| bits.take(8).map(|byte| byte as u8)).collect::<Option<Vec<u8>>>()?;
                Some(plain(config, &sound))
            })
            .collect()
    }
}

fn plain(config: Config, sound: &[u8]) -> Vec<u8> {
    let length = 7 + sound.len();
    let mut out = vec![
        0xFF,
        0xF1,
        // Always the usual kind of AAC, "low complexity".
        1 << 6 | config.rate << 2 | config.channels >> 2,
        config.channels << 6 | (length >> 11) as u8,
        (length >> 3) as u8,
        (length << 5) as u8 | 0x1F,
        0xFC,
    ];
    out.extend_from_slice(sound);
    out
}

/// A number that says how many bytes long it is.
fn number(bits: &mut Bits) -> Option<usize> {
    let bytes = bits.take(2)? + 1;
    bits.take(bytes * 8).map(|n| n as usize)
}

fn config(bits: &mut Bits) -> Option<Config> {
    let newer = bits.bit()?;
    if newer {
        if bits.bit()? {
            return None;
        }
        number(bits)?;
    }
    let together = bits.bit()?;
    let each = bits.take(6)? as usize + 1;
    // More than one programme, or layer of sound.
    if !together || bits.take(4)? != 0 || bits.take(3)? != 0 {
        return None;
    }
    let (rate, channels) = if newer {
        let length = number(bits)?;
        let from = bits.place();
        let about = kind(bits)?;
        bits.skip((from + length).checked_sub(bits.place())?)?;
        about
    } else {
        kind(bits)?
    };
    // Frames say how long they are.
    if bits.take(3)? != 0 {
        return None;
    }
    bits.skip(8)?;
    // Other data, after the sound: only its length is here.
    if bits.bit()? {
        if newer {
            number(bits)?;
        } else {
            while bits.bit()? {
                bits.skip(8)?;
            }
            bits.skip(8)?;
        }
    }
    if bits.bit()? {
        bits.skip(8)?;
    }
    Some(Config { rate, channels, each })
}

/// The sample rate and channels, for the kind of AAC that can be passed on. High efficiency AAC is that
/// too, with more inside it that the decoder finds for itself.
fn kind(bits: &mut Bits) -> Option<(u8, u8)> {
    const PLAIN: u32 = 2;
    const EFFICIENT: [u32; 2] = [5, 29];
    let rate = |bits: &mut Bits| bits.take(4).filter(|rate| *rate < 13);
    let mut kind = bits.take(5)?;
    let (rate, channels) = (rate(bits)?, bits.take(4).filter(|n| (1..8).contains(n))?);
    if EFFICIENT.contains(&kind) {
        bits.take(4).filter(|rate| *rate < 13)?;
        kind = bits.take(5)?;
    }
    // Then that its frames are the usual length, and that it stands alone.
    (kind == PLAIN && bits.take(3)? == 0).then_some((rate as u8, channels as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame from its bits, with the header it should have.
    fn frame(bits: &str) -> Vec<u8> {
        let bits: Vec<u8> = bits.bytes().filter(|b| *b != b' ').map(|b| b - b'0').collect();
        let body: Vec<u8> =
            bits.chunks(8).map(|c| c.iter().enumerate().fold(0, |n, (i, b)| n | b << (7 - i))).collect();
        [&[0x56, 0xE0, body.len() as u8], &body[..]].concat()
    }

    #[test]
    fn sound_is_taken_out_whatever_bit_it_starts_on() {
        let mut latm = Latm::default();
        // Not known yet what it is.
        assert_eq!(latm.unwrap(&frame("1 00000001 11111111")), None);
        // 48 kHz stereo, two frames in one, of two bytes and one.
        let first = frame(
            "0 0 1 000001 0000 000 00010 0011 0010 000 000 11111111 0 0 00000010 10101011 11001101 00000001 11101111",
        );
        assert_eq!(length(&first), Some(first.len()));
        let plain = |length: u8| [0xFF, 0xF1, 0x4C, 0x80, length >> 3, length << 5 | 0x1F, 0xFC].to_vec();
        let expected = vec![[plain(9), vec![0xAB, 0xCD]].concat(), [plain(8), vec![0xEF]].concat()];
        assert_eq!(latm.unwrap(&first), Some(expected));
        // The same again, without saying so.
        let next = latm.unwrap(&frame("1 00000001 00010001 00000001 00100010")).unwrap();
        assert_eq!(next, [[plain(8), vec![0x11]].concat(), [plain(8), vec![0x22]].concat()]);
        // Cut short.
        assert_eq!(latm.unwrap(&frame("1 00000011 00010001")), None);
    }

    #[test]
    fn high_efficiency_sound_is_known_by_what_it_builds_on() {
        let read = |bits: &str| config(&mut Bits::new(&frame(bits)[3..]));
        // 24 kHz stereo that makes 48 kHz, with other data and a checksum.
        let found =
            read("0 1 000000 0000 000 00101 0110 0010 0011 00010 000 000 11111111 1 1 00000001 00000000 1 00000000");
        assert_eq!(found, Some(Config { rate: 6, channels: 2, each: 1 }));
        // The newer way, whose lengths are given: 27 bits here, with 2 that aren't known.
        let found =
            read("1 0 00 00000000 1 000000 0000 000 00 00011011 00101 0110 0010 0011 00010 000 11 000 11111111 0 0");
        assert_eq!(found, Some(Config { rate: 6, channels: 2, each: 1 }));
        // Another kind, frames of another length, two programmes.
        assert_eq!(read("0 1 000000 0000 000 00001 0011 0010 000 000 11111111 0 0"), None);
        assert_eq!(read("0 1 000000 0000 000 00010 0011 0010 100 000 11111111 0 0"), None);
        assert_eq!(read("0 1 000000 0001 000 00010 0011 0010 000 000 11111111 0 0"), None);
    }
}
