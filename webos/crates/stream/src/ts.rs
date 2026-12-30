//! Splits an MPEG transport stream into its video and sound.

use std::collections::HashMap;

const PACKET: usize = 188;
const SYNC: u8 = 0x47;
/// A picture bigger than this is a broken stream.
const LARGEST: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    Hevc,
    Mpeg2,
    Aac,
    /// AAC in the wrapper some broadcasters use instead of ADTS.
    AacLatm,
    Ac3,
    Eac3,
    /// MPEG Layer I, II or III.
    MpegAudio,
}

impl Codec {
    pub fn is_video(self) -> bool {
        matches!(self, Codec::H264 | Codec::Hevc | Codec::Mpeg2)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub pid: u16,
    pub codec: Codec,
    pub language: Option<String>,
    /// It describes the picture, for people who can't see it.
    pub described: bool,
}

#[derive(Debug, PartialEq)]
pub struct Packet {
    pub pid: u16,
    /// When to show it, in 90,000ths of a second. Keeps counting where the stream's own clock
    /// starts again, every 26 hours.
    pub pts: Option<i64>,
    pub data: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Item {
    /// What the stream holds: at the start, and again if it changes.
    Tracks(Vec<Track>),
    Packet(Packet),
}

#[derive(Default)]
struct Section(Vec<u8>);

#[derive(Default)]
struct Pes {
    data: Vec<u8>,
    /// Joined partway through, or something was lost: wait for the next one to start.
    broken: bool,
    counter: Option<u8>,
}

#[derive(Default)]
pub struct Demuxer {
    /// The end of what was fed that isn't a whole packet yet.
    rest: Vec<u8>,
    sections: HashMap<u16, Section>,
    pmt: Option<u16>,
    tracks: Vec<Track>,
    pes: HashMap<u16, Pes>,
    clock: Option<i64>,
    /// Packets that went missing on the way, by the stream's own count.
    pub lost: usize,
}

/// The checksum at the end of the stream's tables: zero over a whole one.
fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(0xFFFF_FFFF, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte) << 24, |crc, _| crc << 1 ^ if crc >> 31 == 1 { 0x04C1_1DB7 } else { 0 })
    })
}

fn pid(bytes: &[u8]) -> u16 {
    u16::from(bytes[0] & 0x1F) << 8 | u16::from(bytes[1])
}

impl Demuxer {
    /// One for the same stream on a new connection, which carries on counting time from here.
    pub fn resumed(&self) -> Demuxer {
        Demuxer { clock: self.clock, ..Demuxer::default() }
    }

    /// Takes the next bytes of the stream, in any size, and gives what they completed.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Item> {
        let mut out = Vec::new();
        self.rest.extend_from_slice(bytes);
        let data = std::mem::take(&mut self.rest);
        let mut at = 0;
        while at + PACKET <= data.len() {
            // In step when this packet and the next, if it's here, both start with the sync byte.
            if data[at] != SYNC || data.get(at + PACKET).is_some_and(|b| *b != SYNC) {
                at += 1;
                continue;
            }
            self.packet(&data[at..at + PACKET], &mut out);
            at += PACKET;
        }
        self.rest = data[at..].to_vec();
        out
    }

    fn packet(&mut self, packet: &[u8], out: &mut Vec<Item>) {
        let (error, start, pid) = (packet[1] & 0x80 != 0, packet[1] & 0x40 != 0, pid(&packet[1..]));
        let (scrambled, adaptation, payload) = (packet[3] & 0xC0 != 0, packet[3] & 0x20 != 0, packet[3] & 0x10 != 0);
        let from = if adaptation { 5 + usize::from(packet[4]) } else { 4 };
        if error || scrambled || !payload || from >= PACKET {
            return;
        }
        let body = &packet[from..];
        if pid == 0 || Some(pid) == self.pmt {
            self.section(pid, start, body, out);
            return;
        }
        let Some(pes) = self.pes.get_mut(&pid) else { return };
        let counter = packet[3] & 0x0F;
        if pes.counter == Some(counter) {
            return; // sent twice, which is allowed
        }
        if pes.counter.is_some_and(|last| (last + 1) & 0x0F != counter) {
            self.lost += 1;
            pes.broken = true;
        }
        pes.counter = Some(counter);
        if start {
            let done = std::mem::replace(&mut pes.data, body.to_vec());
            if !std::mem::take(&mut pes.broken) {
                self.finish(pid, &done, out);
            }
            return;
        }
        if pes.broken || pes.data.is_empty() {
            return;
        }
        if pes.data.len() + body.len() > LARGEST {
            pes.broken = true;
            pes.data.clear();
            return;
        }
        pes.data.extend_from_slice(body);
        // Sound says how long it is, so it needn't wait for the next. Video usually says 0.
        let length = usize::from(pes.data[4]) << 8 | usize::from(pes.data[5]);
        if length > 0 && pes.data.len() >= length + 6 {
            let mut done = std::mem::take(&mut pes.data);
            done.truncate(length + 6);
            self.finish(pid, &done, out);
        }
    }

    fn finish(&mut self, pid: u16, pes: &[u8], out: &mut Vec<Item>) {
        if pes.len() < 9 || pes[..3] != [0, 0, 1] {
            return;
        }
        let from = 9 + usize::from(pes[8]);
        if from >= pes.len() {
            return;
        }
        let pts = (pes[7] & 0x80 != 0 && from >= 14).then(|| {
            let part = |i: usize| i64::from(pes[i]);
            (part(9) >> 1 & 7) << 30 | part(10) << 22 | (part(11) >> 1) << 15 | part(12) << 7 | part(13) >> 1
        });
        let pts = pts.map(|pts| self.unwrap(pts));
        out.push(Item::Packet(Packet { pid, pts, data: pes[from..].to_vec() }));
    }

    fn unwrap(&mut self, pts: i64) -> i64 {
        const AROUND: i64 = 1 << 33;
        let near = self.clock.unwrap_or(pts);
        let step = (pts - near).rem_euclid(AROUND);
        let pts = near + if step > AROUND / 2 { step - AROUND } else { step };
        self.clock = Some(pts);
        pts
    }

    fn section(&mut self, pid: u16, start: bool, body: &[u8], out: &mut Vec<Item>) {
        let section = self.sections.entry(pid).or_default();
        if start {
            let from = 1 + usize::from(body[0]);
            section.0 = body.get(from..).unwrap_or_default().to_vec();
        } else if !section.0.is_empty() {
            section.0.extend_from_slice(body);
        }
        if section.0.len() < 3 {
            return;
        }
        let length = 3 + (usize::from(section.0[1] & 0x0F) << 8 | usize::from(section.0[2]));
        if section.0.len() < length {
            return;
        }
        let mut table = std::mem::take(&mut section.0);
        table.truncate(length);
        if length < 12 || checksum(&table) != 0 {
            return;
        }
        let entries = &table[8..length - 4];
        match table[0] {
            // The first programme listed. Number 0 is network information.
            0 if pid == 0 => {
                self.pmt = entries.chunks_exact(4).find(|e| e[..2] != [0, 0]).map(|e| self::pid(&e[2..]));
            }
            2 => self.tracks(entries, out),
            _ => {}
        }
    }

    fn tracks(&mut self, entries: &[u8], out: &mut Vec<Item>) {
        let mut tracks = Vec::new();
        if entries.len() < 4 {
            return;
        }
        let mut at = 4 + (usize::from(entries[2] & 0x0F) << 8 | usize::from(entries[3]));
        while at + 5 <= entries.len() {
            let entry = &entries[at..];
            let length = usize::from(entry[3] & 0x0F) << 8 | usize::from(entry[4]);
            let Some(about) = entry.get(5..5 + length) else { break };
            let about = descriptors(about);
            if let Some(codec) = codec(entry[0], &about) {
                let language = about.iter().find(|(tag, data)| *tag == 0x0A && data.len() >= 3).map(|(_, data)| data);
                // By its kind, or how British channels mark it: in the "narrative" language.
                let described = language.is_some_and(|data| data.get(3) == Some(&3) || data[..3] == *b"nar");
                let language = language.map(|data| String::from_utf8_lossy(&data[..3]).to_lowercase());
                tracks.push(Track { pid: pid(&entry[1..]), codec, language, described });
            }
            at += 5 + length;
        }
        if tracks != self.tracks {
            self.pes.retain(|pid, _| tracks.iter().any(|t| t.pid == *pid));
            for track in &tracks {
                self.pes.entry(track.pid).or_insert_with(|| Pes { broken: true, ..Pes::default() });
            }
            self.tracks.clone_from(&tracks);
            out.push(Item::Tracks(tracks));
        }
    }
}

fn descriptors(mut data: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    while let [tag, length, rest @ ..] = data {
        let Some(body) = rest.get(..usize::from(*length)) else { break };
        out.push((*tag, body));
        data = &rest[body.len()..];
    }
    out
}

fn codec(kind: u8, about: &[(u8, &[u8])]) -> Option<Codec> {
    Some(match kind {
        0x01 | 0x02 => Codec::Mpeg2,
        0x03 | 0x04 => Codec::MpegAudio,
        0x0F => Codec::Aac,
        0x11 => Codec::AacLatm,
        0x1B => Codec::H264,
        0x24 => Codec::Hevc,
        0x81 => Codec::Ac3,
        0x84 | 0x87 => Codec::Eac3,
        // Private, so a descriptor says what it is: how European broadcasts carry Dolby.
        0x06 => about.iter().find_map(|(tag, data)| match (*tag, *data) {
            (0x6A, _) | (0x05, b"AC-3") => Some(Codec::Ac3),
            (0x7A, _) | (0x05, b"EAC3") => Some(Codec::Eac3),
            (0x7C, _) => Some(Codec::Aac),
            (0x05, b"HEVC") => Some(Codec::Hevc),
            _ => None,
        })?,
        _ => return None,
    })
}
