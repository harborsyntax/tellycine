//! Downloads a playlist's channels. Nothing is kept unless all of it arrived.

use crate::Playlist;
use flate2::bufread::MultiGzDecoder;
use lzma_rust2::XzReader;
use playlists::address::{Kind, kind};
use playlists::m3u::{self, Catchup};
use playlists::xtream::{self, Account, Login};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read};
use std::time::Duration;
use stream::http::{self, Closer, Source, Version};

/// Some servers take a long while to put a big list together.
pub(crate) const PATIENCE: Duration = Duration::from_secs(60);
const LARGEST: u64 = 256 * 1024 * 1024;
/// The most memory unpacking an XZ file may take, in KB. What it takes is up to whoever made the file:
/// 65 MB with `xz -9`, the most of its usual settings, however small the file is.
const XZ_MEMORY: u32 = 80 * 1024;
const NO_CATEGORY: &str = "Uncategorised";
/// What the address of a playlist that's a file here starts with.
pub const SAVED: &str = "file://";

#[derive(Default)]
pub struct Fetched {
    pub categories: Vec<String>,
    pub channels: Vec<Found>,
    /// Addresses of its guides.
    pub guides: Vec<String>,
    /// How many streams the provider allows at once, if it says.
    pub connections: Option<i64>,
}

#[derive(Clone, Default)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub number: Option<i64>,
    /// Its place in `Fetched::categories`.
    pub category: Option<usize>,
    pub logo: Option<String>,
    pub guide_id: Option<String>,
    pub catchup: Catchup,
    pub source: Source,
}

fn open(address: String, closer: &Closer) -> Result<Box<dyn BufRead>, String> {
    if let Some(file) = address.strip_prefix(SAVED) {
        let opened = std::fs::File::open(file).and_then(unzipped);
        return opened.map_err(|e| format!("the playlist's file couldn't be opened: {}", e.kind()));
    }
    let source = Source { patience: Some(PATIENCE), ..Source::new(address) };
    let body = http::open_file(&source, closer, &Version::default())?.ok_or("the server answered 304")?;
    unzipped(body).map_err(|e| e.to_string())
}

/// Unpacks what turns out to be compressed, with gzip or XZ. It can be zipped again for sending.
pub(crate) fn unzipped(input: impl Read + 'static) -> std::io::Result<Box<dyn BufRead>> {
    let mut input: Box<dyn BufRead> = Box::new(BufReader::with_capacity(64 * 1024, input));
    for _ in 0..2 {
        let start = input.fill_buf()?;
        let plain: Box<dyn Read> = if start.starts_with(&[0x1F, 0x8B]) {
            Box::new(MultiGzDecoder::new(input))
        } else if start.starts_with(b"\xFD7zXZ\0") {
            Box::new(XzReader::new_mem_limit(input, true, XZ_MEMORY))
        } else {
            break;
        };
        input = Box::new(BufReader::with_capacity(64 * 1024, plain));
        // Reading the start is what claims the memory.
        input.fill_buf().map_err(|e| match e.kind() {
            ErrorKind::OutOfMemory => Error::new(e.kind(), "it takes too much memory to unpack"),
            _ => e,
        })?;
    }
    Ok(input)
}

fn download(address: String, closer: &Closer) -> Result<Vec<u8>, String> {
    let mut all = Vec::new();
    open(address, closer)?.take(LARGEST).read_to_end(&mut all).map_err(|e| e.to_string())?;
    Ok(all)
}

/// Reads a playlist's channels from its provider. An M3U link with an Xtream login in it is read
/// through the Xtream API when the server has one, as that says more and is far smaller: just the
/// channels, without every film.
pub fn fetch(playlist: &Playlist, closer: &Closer) -> Result<Fetched, String> {
    if let Some(login) = playlist.account() {
        match download(login.api(None), closer).map(|answer| xtream::account(&answer)) {
            Ok(Some(account)) if account.works => return from_xtream(&login, &account, closer),
            Ok(Some(_)) => return Err("the provider didn't accept the login".into()),
            Ok(None) if playlist.login.is_some() => return Err("the server has no Xtream API".into()),
            Err(why) if playlist.login.is_some() || closer.is_closed() => return Err(why),
            _ => {}
        }
    }
    from_m3u(playlist.address.clone(), closer)
}

fn from_xtream(login: &Login, account: &Account, closer: &Closer) -> Result<Fetched, String> {
    let named = xtream::categories(&download(login.api(Some("get_live_categories")), closer)?)?;
    let answer = download(login.api(Some("get_live_streams")), closer)?;
    let mut channels = Vec::new();
    // Categories without channels are left out, so they're numbered once it's known which have any.
    let mut used = vec![false; named.len()];
    let places: HashMap<&str, usize> = named.iter().enumerate().map(|(i, c)| (c.id.as_str(), i)).collect();
    xtream::channels(&answer, |c| {
        let category = c.category.as_deref().and_then(|id| places.get(id)).copied();
        if let Some(category) = category {
            used[category] = true;
        }
        channels.push(Found {
            source: Source::new(login.live(&c.id, account.live_extension())),
            id: c.id,
            guide_id: Some(tidy_guide_id(c.guide_id.as_deref().unwrap_or(&c.name))),
            name: c.name,
            number: c.number,
            category,
            logo: c.logo,
            catchup: Catchup { days: c.catchup_days.map(|days| days as i32), ..Catchup::default() },
        });
    })?;
    let place = |category: usize| used[..category].iter().filter(|used| **used).count();
    let place: Vec<usize> = (0..used.len()).map(place).collect();
    channels.iter_mut().for_each(|c| c.category = c.category.map(|category| place[category]));
    Ok(Fetched {
        categories: named.into_iter().zip(used).filter(|(_, used)| *used).map(|(c, _)| c.name).collect(),
        channels,
        guides: vec![login.guide()],
        connections: account.connections,
    })
}

fn from_m3u(address: String, closer: &Closer) -> Result<Fetched, String> {
    let mut out = Fetched::default();
    let mut places: HashMap<String, usize> = HashMap::new();
    let mut entries = 0;
    let header = m3u::read(open(address, closer)?, |entry| {
        entries += 1;
        if kind(&entry.address) != Kind::Live {
            return;
        }
        let group = entry.group.as_deref().map(str::trim).filter(|g| !g.is_empty()).unwrap_or(NO_CATEGORY);
        let category = *places.entry(group.to_owned()).or_insert_with(|| {
            out.categories.push(group.to_owned());
            out.categories.len() - 1
        });
        let guide_id = entry.guide_id.as_ref().or(entry.guide_name.as_ref()).unwrap_or(&entry.name);
        out.channels.push(Found {
            id: fingerprint(&[group, &entry.name, &entry.address]),
            guide_id: Some(tidy_guide_id(guide_id)),
            name: entry.name,
            number: entry.number.map(i64::from),
            category: Some(category),
            logo: entry.logo,
            catchup: entry.catchup,
            source: Source {
                address: entry.address,
                user_agent: entry.user_agent,
                referrer: entry.referrer,
                patience: None,
            },
        });
    })
    .map_err(|e| e.to_string())?;
    if out.channels.is_empty() {
        return Err(if entries == 0 { "that isn't a playlist" } else { "there are no live channels in it" }.into());
    }
    for channel in &mut out.channels {
        let own = &mut channel.catchup;
        own.kind = own.kind.take().or_else(|| header.catchup.kind.clone());
        own.source = own.source.take().or_else(|| header.catchup.source.clone());
        own.days = own.days.or(header.catchup.days);
    }
    out.guides = header.guides;
    Ok(out)
}

/// As guides are matched: without regard to case.
fn tidy_guide_id(id: &str) -> String {
    id.trim().to_lowercase()
}

/// A short name for a channel from what makes it itself (FNV-1a).
fn fingerprint(parts: &[&str]) -> String {
    let hash = parts
        .join("|")
        .bytes()
        .fold(0xCBF2_9CE4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3));
    format!("{hash:016x}")
}
