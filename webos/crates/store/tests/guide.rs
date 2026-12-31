//! Refreshes guides from a server on this computer.

use flate2::{Compression, Crc, write::GzEncoder};
use lzma_rust2::{XzOptions, XzWriter};
use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use store::file::Named;
use store::guide::{Around, Outcome, Schedules, Summary, refresh, tidy};
use store::pace::Playing;
use store::refresh::{Fetched, Found};
use store::{Playlist, Store};

const NOW: i64 = 1_706_731_200; // 31 January 2024, 20:00 UTC
const HOUR: i64 = 3600;

/// What the server has, by path: a body and its version. And the requests it's had.
#[derive(Default)]
struct Pages {
    pages: Vec<(&'static str, Vec<u8>, Option<&'static str>)>,
    asked: Vec<String>,
}

struct Try {
    folder: PathBuf,
    address: String,
    pages: Arc<Mutex<Pages>>,
    store: Store,
    playing: Playing,
    days: i64,
    changes: Cell<usize>,
}

impl Try {
    fn new(name: &str) -> Try {
        let folder = std::env::temp_dir().join(format!("tellycine-guide-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let pages = Arc::<Mutex<Pages>>::default();
        let theirs = pages.clone();
        std::thread::spawn(move || {
            for socket in listener.incoming() {
                let mut socket = socket.unwrap();
                let mut request = String::new();
                let mut lines = BufReader::new(socket.try_clone().unwrap());
                while !request.ends_with("\r\n\r\n") {
                    lines.read_line(&mut request).unwrap();
                }
                let mut theirs = theirs.lock().unwrap();
                let page = theirs.pages.iter().find(|(path, ..)| request.contains(path)).cloned();
                let (status, body, version) = match page {
                    None => ("404 Not Found", Vec::new(), None),
                    Some((_, _, Some(v))) if request.contains(&format!("If-None-Match: {v}")) => {
                        ("304 Not Modified", Vec::new(), None)
                    }
                    Some((_, body, version)) => ("200 OK", body, version),
                };
                theirs.asked.push(format!("{} {status}", request.split(' ').nth(1).unwrap()));
                let etag = version.map(|v| format!("ETag: {v}\r\n")).unwrap_or_default();
                let head = format!("HTTP/1.1 {status}\r\n{etag}Content-Length: {}\r\n\r\n", body.len());
                let _ = socket.write_all(head.as_bytes()).and_then(|()| socket.write_all(&body));
            }
        });
        let store = Store::open(&folder.join("test.db")).unwrap();
        Try { folder, address, pages, store, playing: Playing::default(), days: 3, changes: Cell::new(0) }
    }

    fn serve(&self, path: &'static str, body: impl Into<Vec<u8>>, version: Option<&'static str>) {
        let mut pages = self.pages.lock().unwrap();
        pages.pages.retain(|(p, ..)| *p != path);
        pages.pages.push((path, body.into(), version));
    }

    /// What's been asked for since last time.
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.pages.lock().unwrap().asked)
    }

    /// Makes one playlist with these guides, and channels with these guide ids.
    fn playlist(&mut self, guides: &[&str], ids: &[&str]) {
        let guides = guides.iter().map(|path| format!("{}{path}", self.address)).collect();
        let named = Named { name: "One".into(), address: "http://one".into(), login: None, guides, combine: false };
        self.store.add_playlists(&[named]).unwrap();
        let channel = |id: &&str| Found { id: (*id).into(), guide_id: Some((*id).into()), ..Found::default() };
        let channels = ids.iter().map(channel).collect();
        self.store.refreshed(1, &Fetched { channels, ..Fetched::default() }, NOW).unwrap();
    }

    fn refresh(&mut self, now: i64) -> Result<Outcome, String> {
        let playlist: Playlist = self.store.playlists().unwrap().remove(0);
        let changed = || self.changes.set(self.changes.get() + 1);
        let around = Around {
            folder: &self.folder,
            playing: &self.playing,
            now,
            days: self.days,
            anyway: false,
            changed: &changed,
        };
        refresh(&mut self.store, &playlist, &around)
    }

    fn imported(&mut self, now: i64) -> Summary {
        match self.refresh(now) {
            Ok(Outcome::Imported(summary)) => summary,
            other => panic!("{other:?}"),
        }
    }

    /// What's on a channel, as "hours from NOW: title".
    fn on(&self, id: &str) -> Vec<String> {
        let found = Schedules::open(&self.folder.join("test.db")).unwrap().of(1, id).unwrap();
        found.iter().map(|p| format!("{}-{}: {}", (p.start - NOW) / HOUR, (p.stop - NOW) / HOUR, p.title)).collect()
    }

    fn files(&self) -> usize {
        let names = std::fs::read_dir(&self.folder).unwrap().map(|f| f.unwrap().file_name());
        names.filter(|name| name.to_string_lossy().starts_with("guide-")).count()
    }
}

impl Drop for Try {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn time(hours: i64) -> String {
    let hours = 20 + hours;
    // Far enough for a test: from 30 January into February.
    let (day, hour) = (31 + hours.div_euclid(24), hours.rem_euclid(24));
    if day <= 31 { format!("202401{day}{hour:02}0000") } else { format!("202402{:02}{hour:02}0000", day - 31) }
}

/// Programmes of an hour each, given as (channel, hours from NOW, title).
fn guide(programmes: &[(&str, i64, &str)]) -> String {
    let mut out = String::from("<tv><channel id=\"X1\"><display-name>By name</display-name></channel>");
    for (channel, start, title) in programmes {
        out += &format!(
            "<programme channel=\"{channel}\" start=\"{}\" stop=\"{}\"><title>{title}</title></programme>",
            time(*start),
            time(start + 1)
        );
    }
    out + "</tv>"
}

#[test]
fn channels_with_programmes_are_known() {
    let mut t = Try::new("known");
    let known = |t: &Try| Schedules::open(&t.folder.join("test.db")).unwrap().known().unwrap();
    t.playlist(&["/a.xml"], &["bbc.uk", "by name", "nothing"]);
    assert!(known(&t).is_empty());
    t.serve("/a.xml", guide(&[("BBC.uk", 0, "Now"), ("X1", 5, "Matched"), ("other", 0, "Someone else's")]), None);
    t.imported(NOW);
    assert_eq!(known(&t), [(1, "bbc.uk".to_owned()), (1, "by name".to_owned())].into());
}

#[test]
fn a_guide_is_kept_for_the_playlists_channels_from_a_while_ago_to_a_few_days_ahead() {
    let mut t = Try::new("kept");
    t.playlist(&["/a.xml"], &["bbc.uk", "by name", "nothing"]);
    let page = guide(&[
        ("BBC.uk", -8, "Too old"),
        ("BBC.uk", 1, "Later"),
        ("BBC.uk", 0, "Now"),
        ("BBC.uk", 0, "Twice"),
        ("X1", 5, "Matched"),
        ("other", 0, "Someone else's"),
        ("BBC.uk", 73, "Too far ahead"),
    ]);
    let mut zip = GzEncoder::new(Vec::new(), Compression::fast());
    zip.write_all(page.as_bytes()).unwrap();
    t.serve("/a.xml", zip.finish().unwrap(), None);
    let summary = t.imported(NOW);
    assert_eq!((summary.read, summary.kept, summary.with, summary.channels), (7, 3, 2, 3));
    assert_eq!(t.on("bbc.uk"), ["0-1: Now", "1-2: Later"]);
    assert_eq!(t.on("by name"), ["5-6: Matched"]);
    assert!(t.on("nothing").is_empty() && t.on("unheard of").is_empty());
    assert_eq!((t.files(), t.changes.get()), (1, 1));
}

fn xz(page: &str) -> Vec<u8> {
    let mut xz = XzWriter::new(Vec::new(), XzOptions::with_preset(6)).unwrap();
    xz.write_all(page.as_bytes()).unwrap();
    xz.finish().unwrap()
}

/// Makes it say it needs 512 MB to unpack: that's a byte of its first block's header, which ends in a
/// checksum.
fn needing_512_mb(mut xz: Vec<u8>) -> Vec<u8> {
    let header = &mut xz[12..];
    let size = (usize::from(header[0]) + 1) * 4;
    header[4] = 34;
    let mut sum = Crc::new();
    sum.update(&header[..size - 4]);
    header[size - 4..size].copy_from_slice(&sum.sum().to_le_bytes());
    xz
}

#[test]
fn a_guide_compressed_with_xz_is_unpacked() {
    let mut t = Try::new("xz");
    t.playlist(&["/a.xml.xz"], &["one"]);
    t.serve("/a.xml.xz", xz(&guide(&[("one", 0, "Now"), ("one", 1, "Later")])), None);
    assert_eq!(t.imported(NOW).kept, 2);
    assert_eq!(t.on("one"), ["0-1: Now", "1-2: Later"]);

    // One that would take too much memory is a failed refresh, and the guide stays.
    t.serve("/a.xml.xz", needing_512_mb(xz(&guide(&[("one", 0, "Another")]))), None);
    assert!(t.refresh(NOW + 13 * HOUR).unwrap_err().ends_with("it takes too much memory to unpack"));
    assert_eq!(t.on("one"), ["0-1: Now", "1-2: Later"]);
}

#[test]
fn a_guide_that_hasnt_changed_isnt_imported_again() {
    let mut t = Try::new("same");
    t.playlist(&["/a.xml", "/b.xml"], &["a", "b"]);
    t.serve("/a.xml", guide(&[("a", 0, "One")]), Some("v1"));
    t.serve("/b.xml", guide(&[("b", 0, "Two")]), None);
    t.imported(NOW);
    assert_eq!(t.asked().len(), 2);
    // Not due yet, then due, and the same: one by the server's word and the other by what's in it.
    assert_eq!(t.refresh(NOW + 11 * HOUR), Ok(Outcome::NotDue));
    assert!(t.asked().is_empty());
    assert_eq!(t.refresh(NOW + 13 * HOUR), Ok(Outcome::Unchanged));
    assert_eq!(t.asked(), ["/a.xml 304 Not Modified", "/b.xml 200 OK"]);
    assert_eq!(t.refresh(NOW + 14 * HOUR), Ok(Outcome::NotDue));
    // One has changed, so the other's needed too.
    t.serve("/b.xml", guide(&[("b", 26, "Three")]), None);
    t.imported(NOW + 26 * HOUR);
    assert_eq!(t.asked().len(), 3);
    assert_eq!(t.on("b"), ["26-27: Three"]);
    // New channels need it again, due or not.
    t.playlist(&["/a.xml", "/b.xml"], &["a", "b", "c"]);
    t.imported(NOW + 26 * HOUR + 60);
    assert_eq!(t.files(), 1);
}

#[test]
fn a_guide_with_more_ahead_is_imported_again_as_time_passes() {
    let mut t = Try::new("trimmed");
    t.playlist(&["/a.xml"], &["a"]);
    t.serve("/a.xml", guide(&[("a", 0, "Now"), ("a", 80, "Later")]), Some("v1"));
    t.imported(NOW);
    assert_eq!(t.on("a"), ["0-1: Now"]);
    t.imported(NOW + 13 * HOUR);
    assert_eq!(t.on("a"), ["80-81: Later"]);
}

#[test]
fn keeping_more_days_imports_it_again() {
    let mut t = Try::new("days");
    t.playlist(&["/a.xml"], &["a"]);
    t.serve("/a.xml", guide(&[("a", 0, "Now"), ("a", 80, "Later")]), Some("v1"));
    t.imported(NOW);
    t.days = 5;
    t.imported(NOW + 60);
    assert_eq!(t.on("a"), ["0-1: Now", "80-81: Later"]);
}

#[test]
fn the_old_guide_stays_when_the_new_one_is_no_good() {
    let mut t = Try::new("bad");
    t.playlist(&["/a.xml"], &["a"]);
    // The first time, nothing's left behind.
    t.serve("/a.xml", "<html>Sorry</html>", None);
    assert_eq!(t.refresh(NOW), Err("there are no programmes in the guide".into()));
    assert_eq!((t.files(), t.on("a").len()), (0, 0));
    assert!(t.playlist_guide_is_retried());

    t.serve("/a.xml", guide(&[("a", 0, "Now")]), None);
    t.imported(NOW);
    t.serve("/a.xml", "", None);
    assert!(t.refresh(NOW + 13 * HOUR).is_err());
    t.pages.lock().unwrap().pages.clear();
    assert_eq!(t.refresh(NOW + 13 * HOUR), Err("the server answered 404".into()));
    assert_eq!((t.files(), t.on("a")), (1, vec!["0-1: Now".to_owned()]));

    // Cut off, what there is of it counts. So does one guide of two.
    let page = guide(&[("a", 14, "Next"), ("a", 15, "Lost")]);
    t.serve("/a.xml", &page[..page.len() - 10], None);
    let summary = t.imported(NOW + 13 * HOUR);
    assert!(summary.trouble.unwrap().contains("couldn't be read to its end"));
    assert_eq!(t.on("a")[0], "14-15: Next");
    t.playlist(&["/a.xml", "/gone.xml"], &["a"]);
    t.serve("/a.xml", page, None);
    assert_eq!(t.imported(NOW + 13 * HOUR + 1).trouble.as_deref(), Some("the server answered 404"));
    assert_eq!(t.on("a"), ["14-15: Next", "15-16: Lost"]);
}

impl Try {
    fn playlist_guide_is_retried(&mut self) -> bool {
        self.asked();
        let _ = self.refresh(NOW + 1);
        !self.asked().is_empty()
    }
}

#[test]
fn programmes_that_overlap_are_cut_short() {
    let mut t = Try::new("overlap");
    t.playlist(&["/a.xml"], &["a"]);
    let long =
        format!("<programme channel=\"a\" start=\"{}\" stop=\"{}\"><title>Long</title></programme>", time(0), time(5));
    t.serve("/a.xml", guide(&[("a", 2, "Short")]).replace("</tv>", &long), None);
    t.imported(NOW);
    assert_eq!(t.on("a"), ["0-2: Long", "2-3: Short"]);
}

#[test]
fn whats_left_of_refreshes_that_were_cut_short_is_deleted() {
    let mut t = Try::new("tidy");
    t.playlist(&["/a.xml"], &["a"]);
    t.serve("/a.xml", guide(&[("a", 0, "Now")]), None);
    t.imported(NOW);
    let file = format!("file://{}", t.folder.join("playlist-2.m3u").display());
    let named = Named { name: "File".into(), address: file, login: None, guides: Vec::new(), combine: false };
    t.store.add(&named, &Fetched::default(), NOW).unwrap();
    for name in ["guide-1-5.db", "guide-1-0.part", "else.db", "playlist-1.m3u", "playlist-2.m3u"] {
        std::fs::write(t.folder.join(name), "x").unwrap();
    }
    tidy(&t.store, &t.folder).unwrap();
    assert_eq!((t.files(), t.on("a").len()), (1, 1));
    assert!(!t.folder.join("playlist-1.m3u").exists() && t.folder.join("playlist-2.m3u").exists());
    assert!(t.folder.join("else.db").exists());
}

/// A guide of a real size, to see how long it takes: run it with `--release --ignored --nocapture`.
#[test]
#[ignore = "takes a while"]
fn a_big_guide() {
    let mut t = Try::new("big");
    let ids: Vec<String> = (0..4000).map(|i| format!("channel{i}.uk")).collect();
    t.playlist(&["/a.xml"], &ids.iter().map(String::as_str).collect::<Vec<_>>());
    let mut page = String::from("<tv>");
    let about = "Someone does something somewhere, and somebody else finds out about it. ".repeat(3);
    for channel in 0..8000 {
        for start in -24..96 {
            page += &format!(
                "<programme channel=\"channel{channel}.uk\" start=\"{} +0000\" stop=\"{} +0000\"><title lang=\"en\">Programme {start} &amp; more</title><desc lang=\"en\">{about}</desc><category>News</category></programme>\n",
                time(start),
                time(start + 1)
            );
        }
    }
    println!("{} MB", page.len() / 1_000_000);
    t.serve("/a.xml", page, None);
    let summary = t.imported(NOW);
    println!("{summary:?}");
    let size: u64 = std::fs::read_dir(&t.folder).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
    println!("{} MB kept", size / 1_000_000);
    let mut schedules = Schedules::open(&t.folder.join("test.db")).unwrap();
    let started = std::time::Instant::now();
    for i in 0..1000 {
        assert_eq!(schedules.of(1, &format!("channel{i}.uk")).unwrap().len(), 78);
    }
    println!("{:?} to read a channel", started.elapsed() / 1000);
}
