//! Channels' logos: fetched, made small enough for the guide, and kept so that's only done once.

use crate::Result;
use crate::guide::fingerprint;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use image::imageops::{self, FilterType};
use image::{ImageReader, Limits, RgbaImage};
use rusqlite::{Connection, OptionalExtension, params};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use stream::http::{self, Closer, Source};

/// The most room there is for one, in pixels. `VERSION` goes up if this changes.
pub const ROOM: (u32, u32) = (76, 50);
const VERSION: i64 = 1;
/// How much bigger a small one's made, at most.
const GROWS: f32 = 1.5;
/// The largest file that's read, the largest picture, and the most memory for reading it.
const LARGEST: u64 = 4 * 1024 * 1024;
const SIDE: u32 = 4096;
const MEMORY: u64 = 32 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(8);
const DAY: i64 = 24 * 60 * 60;
/// How long one's good for, and how long to believe there isn't one.
const GOOD: i64 = 30 * DAY;
const MISSING: i64 = 3 * DAY;
/// How many are kept, and how many of the oldest go to make room.
const KEPT: i64 = 6000;
const GO: i64 = 1000;

/// A small picture, as red, green, blue and opacity, with the colours multiplied by the opacity.
#[derive(Clone, Debug, PartialEq)]
pub struct Logo {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// What's known of a logo.
#[derive(Debug, PartialEq)]
pub struct Kept {
    /// `None` if there's nothing usable at its address.
    pub logo: Option<Logo>,
    /// Whether it's time to look again.
    pub old: bool,
}

#[derive(Debug, PartialEq)]
pub enum Wrong {
    /// It isn't there, or isn't a picture that can be shown, so trying again soon won't help.
    Nothing(String),
    /// The server couldn't be reached, or didn't manage it.
    Server(String),
}

pub struct Logos(Connection);

impl Logos {
    pub fn open(file: &Path) -> Result<Logos> {
        Logos::set_up(Connection::open(file)?)
    }

    pub fn in_memory() -> Result<Logos> {
        Logos::set_up(Connection::open_in_memory()?)
    }

    fn set_up(db: Connection) -> Result<Logos> {
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // Losing the last few when the power goes doesn't matter.
        db.pragma_update(None, "synchronous", "OFF")?;
        let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version != VERSION {
            db.execute_batch(
                "DROP TABLE IF EXISTS logos;
                 -- By a fingerprint of the address. Without pixels if there's nothing usable there.
                 CREATE TABLE logos (
                     address TEXT PRIMARY KEY,
                     fetched INTEGER NOT NULL,
                     width INTEGER NOT NULL,
                     height INTEGER NOT NULL,
                     pixels BLOB
                 );
                 CREATE INDEX logos_fetched ON logos (fetched);",
            )?;
            db.pragma_update(None, "user_version", VERSION)?;
        }
        Ok(Logos(db))
    }

    /// What's known of the logo at this address, if it's been looked at.
    pub fn get(&self, address: &str, now: i64) -> Result<Option<Kept>> {
        let row = |row: &rusqlite::Row| {
            Ok((row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?, row.get::<_, Option<Vec<u8>>>(3)?))
        };
        let mut find = self.0.prepare_cached("SELECT fetched, width, height, pixels FROM logos WHERE address = ?")?;
        let Some((fetched, width, height, zipped)) =
            find.query_row([fingerprint(address.as_bytes())], row).optional()?
        else {
            return Ok(None);
        };
        let logo = zipped.and_then(|zipped| {
            let mut pixels = Vec::new();
            ZlibDecoder::new(&*zipped).read_to_end(&mut pixels).ok()?;
            Some(Logo { width, height, pixels }).filter(|logo| logo.pixels.len() == (width * height * 4) as usize)
        });
        let good = if logo.is_some() { GOOD } else { MISSING };
        Ok(Some(Kept { logo, old: !(0..good).contains(&(now - fetched)) }))
    }

    /// Keeps the logo from this address, or that there isn't one.
    pub fn keep(&self, address: &str, logo: Option<&Logo>, now: i64) -> Result<()> {
        let (width, height) = logo.map_or((0, 0), |logo| (logo.width, logo.height));
        let zipped = logo.and_then(|logo| {
            let mut zip = ZlibEncoder::new(Vec::new(), Compression::fast());
            zip.write_all(&logo.pixels).ok()?;
            zip.finish().ok()
        });
        self.0.prepare_cached("INSERT OR REPLACE INTO logos VALUES (?, ?, ?, ?, ?)")?.execute(params![
            fingerprint(address.as_bytes()),
            now,
            width,
            height,
            zipped
        ])?;
        let count: i64 = self.0.prepare_cached("SELECT count(*) FROM logos")?.query_row([], |row| row.get(0))?;
        if count > KEPT {
            self.0.execute(
                "DELETE FROM logos WHERE address IN (SELECT address FROM logos ORDER BY fetched LIMIT ?)",
                [GO],
            )?;
        }
        Ok(())
    }
}

/// Fetches a logo and makes it small.
pub fn fetch(address: &str) -> std::result::Result<Logo, Wrong> {
    let source = Source { patience: Some(PATIENCE), ..Source::new(address) };
    let body = http::open(&source, &Closer::default()).map_err(|why| {
        // The rest of the 400s and all of the 500s can be passing trouble.
        let gone = ["400", "401", "403", "404", "410"].iter().any(|n| why == format!("the server answered {n}"));
        if gone { Wrong::Nothing(why) } else { Wrong::Server(why) }
    })?;
    let mut file = Vec::new();
    body.take(LARGEST + 1).read_to_end(&mut file).map_err(|e| Wrong::Server(e.to_string()))?;
    if file.len() as u64 > LARGEST {
        return Err(Wrong::Nothing("it's too large".into()));
    }
    small(&file).map_err(Wrong::Nothing)
}

/// Reads a picture and makes it fit in `ROOM`, without any empty border it has.
fn small(file: &[u8]) -> std::result::Result<Logo, String> {
    // A large one takes a lot of memory, so there's only ever one being read.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut reader = ImageReader::new(Cursor::new(file)).with_guessed_format().map_err(|e| e.to_string())?;
    let mut limits = Limits::default();
    (limits.max_image_width, limits.max_image_height, limits.max_alloc) = (Some(SIDE), Some(SIDE), Some(MEMORY));
    reader.limits(limits);
    let mut picture = reader.decode().map_err(|e| e.to_string())?.into_rgba8();
    let [x, y, width, height] = filled(&picture).ok_or("it's empty")?;
    // Multiplied first, so that whatever colour the clear parts have doesn't get mixed in.
    for pixel in picture.pixels_mut() {
        let opacity = u16::from(pixel[3]);
        pixel.0[..3].iter_mut().for_each(|part| *part = ((u16::from(*part) * opacity + 127) / 255) as u8);
    }
    let scale = (ROOM.0 as f32 / width as f32).min(ROOM.1 as f32 / height as f32).min(GROWS);
    let size = |side: u32, most: u32| ((side as f32 * scale).round() as u32).clamp(1, most);
    let (width_to, height_to) = (size(width, ROOM.0), size(height, ROOM.1));
    let part = imageops::crop_imm(&picture, x, y, width, height);
    let small = imageops::resize(&*part, width_to, height_to, FilterType::Triangle);
    Ok(Logo { width: width_to, height: height_to, pixels: small.into_raw() })
}

/// The part of a picture that has something in it.
fn filled(picture: &RgbaImage) -> Option<[u32; 4]> {
    let (width, height) = picture.dimensions();
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for (x, y, pixel) in picture.enumerate_pixels() {
        if pixel[3] > 16 {
            (left, top) = (left.min(x), top.min(y));
            (right, bottom) = (right.max(x + 1), bottom.max(y + 1));
        }
    }
    (left < right).then(|| [left, top, right - left, bottom - top])
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    fn file(picture: &RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    /// Red in the middle of a clear green picture.
    fn red(width: u32, height: u32, border: u32) -> RgbaImage {
        RgbaImage::from_fn(width, height, |x, y| {
            let inside = (border..width - border).contains(&x) && (border..height - border).contains(&y);
            if inside { Rgba([255, 0, 0, 255]) } else { Rgba([0, 255, 0, 0]) }
        })
    }

    #[test]
    fn a_logo_fits_its_room_without_its_border() {
        let logo = small(&file(&red(600, 500, 200), ImageFormat::Png)).unwrap();
        assert_eq!((logo.width, logo.height), (76, 38));
        assert_eq!(logo.pixels.len(), 76 * 38 * 4);
        // None of the clear part's green gets in.
        assert!(logo.pixels.chunks(4).all(|pixel| pixel == [255, 0, 0, 255]));
    }

    #[test]
    fn a_tall_one_fits_too_and_a_small_one_grows_only_so_much() {
        let logo = small(&file(&red(100, 500, 0), ImageFormat::Png)).unwrap();
        assert_eq!((logo.width, logo.height), (10, 50));
        let logo = small(&file(&red(20, 10, 0), ImageFormat::Png)).unwrap();
        assert_eq!((logo.width, logo.height), (30, 15));
    }

    #[test]
    fn what_isnt_a_picture_is_refused() {
        assert!(small(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
        assert!(small(b"").is_err());
        assert!(small(&file(&red(40, 40, 20), ImageFormat::Png)).is_err());
        let half = file(&red(300, 300, 0), ImageFormat::Png);
        assert!(small(&half[..half.len() / 2]).is_err());
    }

    #[test]
    fn logos_are_kept_until_theyre_old() {
        let logos = Logos::in_memory().unwrap();
        let logo = Logo { width: 2, height: 1, pixels: vec![1, 2, 3, 4, 5, 6, 7, 8] };
        assert_eq!(logos.get("http://a", 0).unwrap(), None);
        logos.keep("http://a", Some(&logo), 1000).unwrap();
        logos.keep("http://b", None, 1000).unwrap();
        let fresh = Kept { logo: Some(logo.clone()), old: false };
        assert_eq!(logos.get("http://a", 1000 + 4 * DAY).unwrap(), Some(fresh));
        assert_eq!(logos.get("http://a", 1000 + 31 * DAY).unwrap(), Some(Kept { logo: Some(logo), old: true }));
        assert_eq!(logos.get("http://b", 1000 + DAY).unwrap(), Some(Kept { logo: None, old: false }));
        assert!(logos.get("http://b", 1000 + 4 * DAY).unwrap().unwrap().old);
    }

    #[test]
    fn the_oldest_go_when_there_are_too_many() {
        let logos = Logos::in_memory().unwrap();
        logos.0.execute_batch("BEGIN").unwrap();
        for i in 0..=KEPT {
            logos.keep(&format!("http://{i}"), None, i).unwrap();
        }
        logos.0.execute_batch("COMMIT").unwrap();
        assert_eq!(logos.get("http://999", 0).unwrap(), None);
        assert!(logos.get("http://1000", 0).unwrap().is_some());
        assert!(logos.get(&format!("http://{KEPT}"), 0).unwrap().is_some());
    }
}
