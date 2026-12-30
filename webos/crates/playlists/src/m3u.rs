//! M3U and M3U8 playlists, read a line at a time so their size doesn't matter.

use std::io::{BufRead, Read};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header {
    /// The guides the playlist names, in `url-tvg` and the like.
    pub guides: Vec<String>,
    /// Catch-up for channels that don't give their own.
    pub catchup: Catchup,
}

/// How to replay past programmes, as the playlist writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catchup {
    /// `default`, `append`, `shift`, `flussonic`, `xc`...
    pub kind: Option<String>,
    pub source: Option<String>,
    pub days: Option<i32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub name: String,
    pub address: String,
    pub guide_id: Option<String>,
    pub guide_name: Option<String>,
    pub logo: Option<String>,
    pub group: Option<String>,
    pub number: Option<i32>,
    pub user_agent: Option<String>,
    pub referrer: Option<String>,
    pub catchup: Catchup,
}

/// A line longer than this isn't a playlist's.
const LONGEST: u64 = 1024 * 1024;

fn some(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn after<'a>(line: &'a str, start: &str) -> Option<&'a str> {
    let head = line.get(..start.len())?;
    head.eq_ignore_ascii_case(start).then(|| &line[start.len()..])
}

/// Reads a playlist, giving each entry as it's found.
pub fn read(mut from: impl BufRead, mut entry: impl FnMut(Entry)) -> std::io::Result<Header> {
    let mut header = Header::default();
    let mut info: Option<String> = None;
    let (mut group, mut user_agent, mut referrer) = (None, None, None);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if (&mut from).take(LONGEST).read_until(b'\n', &mut bytes)? == 0 {
            return Ok(header);
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_start_matches('\u{feff}').trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = after(line, "#EXTM3U") {
            let about = attributes(rest);
            for guides in ["url-tvg", "x-tvg-url", "tvg-url"].iter().filter_map(|name| about.get(name)) {
                for guide in guides.split(',').filter_map(some) {
                    if !header.guides.contains(&guide) {
                        header.guides.push(guide);
                    }
                }
            }
            header.catchup = about.catchup(&["catchup-days"]);
        } else if after(line, "#EXTINF").is_some() {
            info = Some(line.to_owned());
        } else if let Some(rest) = after(line, "#EXTGRP:") {
            group = some(rest);
        } else if let Some(rest) = after(line, "#EXTVLCOPT:") {
            let (name, value) = rest.split_once('=').unwrap_or((rest, ""));
            match name.trim().to_lowercase().as_str() {
                "http-user-agent" => user_agent = some(value),
                "http-referrer" | "http-referer" => referrer = some(value),
                _ => {}
            }
        } else if !line.starts_with('#') {
            let start = Entry {
                group: group.take(),
                user_agent: user_agent.take(),
                referrer: referrer.take(),
                ..Entry::default()
            };
            if let Some(found) = build(info.take().as_deref(), line, start) {
                entry(found);
            }
        }
    }
}

/// Whether it starts as addresses do, whatever kind they are: "http://", "rtp://".
fn is_address(text: &str) -> bool {
    let kind = text.split_once("://").map(|(kind, _)| kind);
    kind.is_some_and(|kind| !kind.is_empty() && kind.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c)))
}

fn build(info: Option<&str>, line: &str, mut entry: Entry) -> Option<Entry> {
    // Some playlists put headers after the address, as Kodi does: http://host/stream|User-Agent=x
    let (address, headers) = match line.split_once('|') {
        Some((address, headers)) if !address.is_empty() => (address.trim(), headers),
        _ => (line, ""),
    };
    for (name, value) in headers.split('&').filter_map(|part| part.split_once('=')) {
        match (name.trim().to_lowercase().as_str(), some(value)) {
            ("user-agent", Some(value)) => entry.user_agent = Some(value),
            ("referer" | "referrer", Some(value)) => entry.referrer = Some(value),
            _ => {}
        }
    }
    // Anything can be opened as a playlist, such as a web page or a channel's own video.
    if !is_address(address) {
        return None;
    }
    entry.address = address.to_owned();
    let file = address.rsplit('/').next().and_then(some).unwrap_or_else(|| address.to_owned());
    let Some(info) = info else {
        return Some(Entry { name: file, ..entry });
    };

    // #EXTINF:-1 key="value" key2="value, with comma",Name
    let body = info.split_once(':').map_or("", |(_, body)| body);
    let (about, title) = split_title(body);
    let about = attributes(about);
    entry.guide_name = about.text("tvg-name");
    entry.name = some(title).or_else(|| entry.guide_name.clone()).unwrap_or(file);
    entry.guide_id = about.text("tvg-id");
    entry.logo = about.text("tvg-logo").or_else(|| about.text("logo"));
    entry.group = about.text("group-title").or(entry.group);
    entry.number = about.number("tvg-chno");
    entry.user_agent = about.text("user-agent").or(entry.user_agent);
    entry.referrer = about.text("referrer").or_else(|| about.text("http-referrer")).or(entry.referrer);
    entry.catchup = about.catchup(&["catchup-days", "tvg-rec", "timeshift"]);
    Some(entry)
}

/// Splits at the comma before the title, which isn't one inside quotes.
fn split_title(body: &str) -> (&str, &str) {
    let mut quoted = false;
    for (at, c) in body.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => return (&body[..at], &body[at + 1..]),
            _ => {}
        }
    }
    (body, "")
}

/// `key="value"`, `key='value'` or `key=value` pairs, with the keys in lower case.
struct Attributes(Vec<(String, String)>);

impl Attributes {
    /// The last one given counts.
    fn get(&self, name: &str) -> Option<&str> {
        self.0.iter().rev().find(|(n, _)| n == name).map(|(_, value)| value.as_str())
    }

    fn text(&self, name: &str) -> Option<String> {
        self.get(name).and_then(some)
    }

    fn number(&self, name: &str) -> Option<i32> {
        self.get(name)?.parse().ok()
    }

    fn catchup(&self, days: &[&str]) -> Catchup {
        Catchup {
            kind: self.get("catchup").or_else(|| self.get("catchup-type")).and_then(some),
            source: self.text("catchup-source"),
            days: days.iter().find_map(|name| self.get(name)).and_then(|days| days.parse().ok()),
        }
    }
}

fn attributes(text: &str) -> Attributes {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let end = rest.find(|c: char| c == '=' || c.is_whitespace()).unwrap_or(rest.len());
        let (key, tail) = rest.split_at(end);
        let Some(tail) = tail.strip_prefix('=') else {
            // On its own, such as the length: "-1".
            rest = tail.trim_start();
            continue;
        };
        let (value, tail) = match tail.chars().next() {
            Some(quote @ ('"' | '\'')) => {
                let tail = &tail[1..];
                tail.split_once(quote).unwrap_or((tail, ""))
            }
            _ => tail.split_at(tail.find(char::is_whitespace).unwrap_or(tail.len())),
        };
        if !key.is_empty() {
            out.push((key.to_lowercase(), value.trim().to_owned()));
        }
        rest = tail.trim_start();
    }
    Attributes(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::address::{Kind, kind};

    fn parse(text: &str) -> (Header, Vec<Entry>) {
        let mut entries = Vec::new();
        let header = read(text.as_bytes(), |entry| entries.push(entry)).unwrap();
        (header, entries)
    }

    #[test]
    fn reads_attributes_and_the_header() {
        let (header, entries) = parse(
            "\u{feff}#EXTM3U url-tvg=\"http://epg.example/a.xml.gz,http://epg.example/b.xml\" x-tvg-url=\"http://epg.example/a.xml.gz\"
            #EXTINF:-1 tvg-id=\"bbc1.uk\" catchup=\"default\" catchup-source=\"?utc={utc}\" catchup-days=\"5\" tvg-name=\"BBC One\" tvg-chno=\"101\" tvg-logo=\"http://logo/bbc1.png\" group-title=\"UK, General\",BBC One HD
            http://host/live/u/p/1.ts

            #EXTINF:0,Plain Channel
            #EXTGRP:Misc
            #EXTVLCOPT:http-user-agent=Kodi/20
            http://host/plain.m3u8
            #EXTINF:-1 tvg-id=\"\" group-title=\"Movies\",The Movie (2020)
            http://host/movie/u/p/55.mkv|User-Agent=VLC&Referer=http://ref",
        );
        assert_eq!(header.guides, ["http://epg.example/a.xml.gz", "http://epg.example/b.xml"]);
        assert_eq!(entries.len(), 3);

        let bbc = &entries[0];
        assert_eq!(bbc.name, "BBC One HD");
        assert_eq!(bbc.guide_id.as_deref(), Some("bbc1.uk"));
        assert_eq!(bbc.guide_name.as_deref(), Some("BBC One"));
        assert_eq!(bbc.logo.as_deref(), Some("http://logo/bbc1.png"));
        assert_eq!(bbc.group.as_deref(), Some("UK, General"));
        assert_eq!(bbc.number, Some(101));
        assert_eq!(kind(&bbc.address), Kind::Live);
        assert_eq!(
            bbc.catchup,
            Catchup { kind: Some("default".into()), source: Some("?utc={utc}".into()), days: Some(5) }
        );

        let plain = &entries[1];
        assert_eq!(plain.name, "Plain Channel");
        assert_eq!(plain.group.as_deref(), Some("Misc"));
        assert_eq!(plain.user_agent.as_deref(), Some("Kodi/20"));

        let film = &entries[2];
        assert_eq!(film.guide_id, None);
        assert_eq!(film.address, "http://host/movie/u/p/55.mkv");
        assert_eq!(film.user_agent.as_deref(), Some("VLC"));
        assert_eq!(film.referrer.as_deref(), Some("http://ref"));
        assert_eq!(kind(&film.address), Kind::Movie);
    }

    #[test]
    fn handles_bare_addresses_and_windows_lines() {
        let (_, entries) = parse("#EXTM3U\r\nhttp://a/b/c.mp4\r\n#EXTINF:-1,Name, with comma\r\nhttp://x/y\r\n");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "c.mp4");
        assert_eq!(entries[1].name, "Name, with comma");
    }

    #[test]
    fn the_google_play_review_playlist_parses() {
        let file = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../play/review-playlist.m3u"));
        let (_, entries) = parse(&file.unwrap());
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Akamai live test stream", "Apple HLS test pattern", "Big Buck Bunny", "Tears of Steel"]);
        assert!(entries.iter().all(|e| e.address.starts_with("https://")));
    }

    #[test]
    fn what_isnt_an_address_isnt_a_channel() {
        let page = "<!DOCTYPE html>\n<a href=\"http://h/x\">Sign in</a>\nplain words\n";
        let video = "G@\u{0}\u{10}\u{0}\n\u{1}\u{2}//\n";
        assert!(parse(page).1.is_empty() && parse(video).1.is_empty());
        let list = "#EXTINF:-1,Gone\nnowhere\n#EXTINF:-1,Here\nrtp://239.0.0.1:5000\n";
        assert_eq!(parse(list).1.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Here"]);
    }

    #[test]
    fn damaged_text_doesnt_stop_it() {
        let (_, entries) =
            parse("#EXTINF:-1 tvg-id=\"open,Na\u{308}me\nhttp://x/1\n#EXTINF\nhttp://x/2\n|x=y\n#é\n=\n");
        assert_eq!(entries.len(), 2);
        let mut names = Vec::new();
        read(&b"#EXTINF:-1,Caf\xe9\nhttp://x/1\n"[..], |entry| names.push(entry.name)).unwrap();
        assert_eq!(names, ["Caf\u{fffd}"]);
    }
}
