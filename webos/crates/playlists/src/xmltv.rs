//! XMLTV guides, read as they arrive, as they can be hundreds of megabytes. Real ones have mistakes
//! in them, so whatever can be made sense of is kept.

use quick_xml::Reader;
use quick_xml::XmlVersion;
use quick_xml::escape::{resolve_html5_entity, unescape_with};
use quick_xml::events::{BytesRef, BytesStart, Event};
use std::io::{BufRead, Read, Result};

/// How many of a programme's categories are kept.
const CATEGORIES: usize = 3;
/// Read at a time.
const CHUNK: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Programme {
    /// In seconds since 1970.
    pub start: i64,
    pub stop: i64,
    /// Empty if the guide doesn't give one.
    pub title: String,
    pub description: Option<String>,
    /// All of them, as "Sport, Football".
    pub category: Option<String>,
}

/// What's done with a guide as it's read.
pub trait Guide {
    fn channel(&mut self, id: &str, names: &[String]);
    /// Whether to read the rest of a programme. Most of a big guide can be for other channels.
    fn wants(&mut self, channel: &str, start: i64, stop: i64) -> bool;
    fn programme(&mut self, channel: &str, programme: Programme);
}

/// Reads a guide to its end, or as far as it goes: then what's been read so far still counts.
pub fn read(input: impl Read, guide: &mut impl Guide) -> std::result::Result<(), String> {
    let mut reader = Reader::from_reader(Tidy::new(input));
    let config = reader.config_mut();
    config.allow_dangling_amp = true;
    config.allow_unmatched_ends = true;
    config.check_end_names = false;
    let mut file = File { reader, buffer: Vec::new() };
    loop {
        file.buffer.clear();
        match file.reader.read_event_into(&mut file.buffer).map_err(|e| e.to_string())? {
            Event::Start(tag) if tag.name().as_ref() == "channel" => {
                let id = attribute(&tag, "id");
                let mut names = Vec::new();
                file.inside("channel", |name, text| {
                    let text = text.trim();
                    if name == "display-name" && !text.is_empty() {
                        names.push(text.to_owned());
                    }
                })?;
                if let Some(id) = id.filter(|id| !id.trim().is_empty()) {
                    guide.channel(&id, &names);
                }
            }
            Event::Start(tag) if tag.name().as_ref() == "programme" => {
                let Some((channel, start, stop)) = wanted(&tag, guide) else {
                    file.inside("programme", |_, _| {})?;
                    continue;
                };
                let (mut title, mut description, mut category) = (None, None, None);
                file.inside("programme", |name, text| match name {
                    "title" if title.is_none() => title = Some(text.trim().to_owned()),
                    "desc" if description.is_none() => description = Some(text.trim().to_owned()),
                    "category" => add_category(&mut category, text.trim()),
                    _ => {}
                })?;
                let description = description.filter(|text| !text.is_empty());
                let title = title.unwrap_or_default();
                guide.programme(&channel, Programme { start, stop, title, description, category });
            }
            Event::Empty(tag) if tag.name().as_ref() == "channel" => {
                if let Some(id) = attribute(&tag, "id").filter(|id| !id.trim().is_empty()) {
                    guide.channel(&id, &[]);
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// A programme's channel and times, if it has them and it's wanted.
fn wanted(tag: &BytesStart, guide: &mut impl Guide) -> Option<(String, i64, i64)> {
    let channel = attribute(tag, "channel").filter(|channel| !channel.trim().is_empty())?;
    let start = time(&attribute(tag, "start")?)?;
    let stop = time(&attribute(tag, "stop")?)?;
    guide.wants(&channel, start, stop).then_some((channel, start, stop))
}

fn attribute(tag: &BytesStart, name: &str) -> Option<String> {
    let found = tag.try_get_attribute(name).ok()??;
    Some(match found.normalized_value(XmlVersion::Implicit1_0) {
        Ok(value) => value.into_owned(),
        Err(_) => found.value.into_owned(),
    })
}

/// The first few, once each. Guides often list the general one first.
fn add_category(all: &mut Option<String>, next: &str) {
    match all {
        _ if next.is_empty() => {}
        None => *all = Some(next.to_owned()),
        Some(all) => {
            let known = |name: &str| name.to_lowercase() == next.to_lowercase();
            if all.split(", ").count() < CATEGORIES && !all.split(", ").any(known) {
                *all += ", ";
                *all += next;
            }
        }
    }
}

struct File<R> {
    reader: Reader<R>,
    buffer: Vec<u8>,
}

impl<R: BufRead> File<R> {
    /// Reads on to the end of the element `name`, which has just started. `each` is given the elements
    /// in it, and all the text in them.
    fn inside(&mut self, name: &str, mut each: impl FnMut(&str, &str)) -> std::result::Result<(), String> {
        let mut child: Option<String> = None;
        let mut text = String::new();
        loop {
            self.buffer.clear();
            match self.reader.read_event_into(&mut self.buffer).map_err(|e| e.to_string())? {
                Event::Start(tag) => {
                    if child.is_none() {
                        child = Some(tag.name().as_ref().to_owned());
                        text.clear();
                    }
                }
                Event::End(tag) => {
                    let ended = tag.name();
                    if ended.as_ref() == name {
                        return Ok(());
                    }
                    if child.as_deref() == Some(ended.as_ref()) {
                        // Some are escaped twice.
                        let again = text.contains('&').then(|| unescape_with(&text, resolve_html5_entity).ok());
                        each(ended.as_ref(), again.flatten().as_deref().unwrap_or(&text));
                        child = None;
                    }
                }
                Event::Text(more) if child.is_some() => text += &more,
                Event::CData(more) if child.is_some() => text += &more,
                Event::GeneralRef(more) if child.is_some() => add_reference(&mut text, &more),
                Event::Eof => return Ok(()),
                _ => {}
            }
        }
    }
}

/// A character written as `&amp;` or `&#38;`, or what was written if that's nothing known.
fn add_reference(text: &mut String, reference: &BytesRef) {
    if let Ok(Some(c)) = reference.resolve_char_ref() {
        text.push(c);
    } else if let Some(known) = resolve_html5_entity(reference) {
        *text += known;
    } else {
        text.push('&');
        *text += reference;
        text.push(';');
    }
}

/// XMLTV's times: `20240131203000 +0100`, `202401312030 -0500` or `20240131203000+0000`, and without
/// an offset it's UTC. In seconds since 1970.
pub fn time(text: &str) -> Option<i64> {
    let text = text.trim();
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (digits, rest) = text.split_at(digits);
    if digits.len() < 12 {
        return None;
    }
    let part = |from: usize, to: usize| digits[from..to].parse::<i64>().ok();
    let (year, month, day) = (part(0, 4)?, part(4, 6)?, part(6, 8)?);
    let (hour, minute) = (part(8, 10)?, part(10, 12)?);
    let second = if digits.len() >= 14 { part(12, 14)? } else { 0 };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return None,
    };
    if !(1..=days).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    // Days since 1970, counting years from March so that a leap day comes last.
    let (year, month) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 719_469;
    Some(((days * 24 + hour) * 60 + minute) * 60 + second - offset(rest.trim()).unwrap_or(0))
}

fn offset(text: &str) -> Option<i64> {
    let sign = if text.starts_with('-') { -1 } else { 1 };
    let digits = text.strip_prefix(['+', '-'])?.replace(':', "");
    let (hours, minutes) = (digits.get(..2)?.parse::<i64>().ok()?, digits.get(2..4)?.parse::<i64>().ok()?);
    (hours <= 18 && minutes <= 59).then_some(sign * (hours * 60 + minutes) * 60)
}

/// Passes text on as valid UTF-8. Bytes that aren't are taken as Latin-1, which older guides are
/// written in, whatever they say.
struct Tidy<R> {
    input: R,
    raw: Vec<u8>,
    ready: Vec<u8>,
    at: usize,
}

impl<R: Read> Tidy<R> {
    fn new(input: R) -> Tidy<R> {
        Tidy { input, raw: Vec::new(), ready: Vec::new(), at: 0 }
    }

    fn fill(&mut self) -> Result<()> {
        (self.at, _) = (0, self.ready.clear());
        while self.ready.is_empty() {
            let kept = self.raw.len();
            self.raw.resize(kept + CHUNK, 0);
            let got = self.input.read(&mut self.raw[kept..]);
            self.raw.truncate(kept + *got.as_ref().unwrap_or(&0));
            let ended = got? == 0;
            let mut rest = &self.raw[..];
            loop {
                match std::str::from_utf8(rest) {
                    Ok(_) => {
                        self.ready.extend(rest);
                        rest = &[];
                        break;
                    }
                    Err(e) => {
                        let (good, bad) = rest.split_at(e.valid_up_to());
                        self.ready.extend(good);
                        // Cut off at the end of this piece: the next has the rest of it.
                        if e.error_len().is_none() && !ended {
                            rest = bad;
                            break;
                        }
                        self.ready.extend(char::from(bad[0]).encode_utf8(&mut [0; 4]).as_bytes());
                        rest = &bad[1..];
                    }
                }
            }
            let left = rest.len();
            self.raw.drain(..self.raw.len() - left);
            if ended {
                break;
            }
        }
        Ok(())
    }
}

impl<R: Read> Read for Tidy<R> {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        let ready = self.fill_buf()?;
        let count = ready.len().min(into.len());
        into[..count].copy_from_slice(&ready[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl<R: Read> BufRead for Tidy<R> {
    fn fill_buf(&mut self) -> Result<&[u8]> {
        if self.at >= self.ready.len() {
            self.fill()?;
        }
        Ok(&self.ready[self.at..])
    }

    fn consume(&mut self, count: usize) {
        self.at += count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Kept {
        channels: Vec<(String, Vec<String>)>,
        programmes: Vec<Programme>,
        only: Option<&'static str>,
    }

    impl Guide for Kept {
        fn channel(&mut self, id: &str, names: &[String]) {
            self.channels.push((id.into(), names.into()));
        }

        fn wants(&mut self, channel: &str, _: i64, _: i64) -> bool {
            self.only.is_none_or(|only| only == channel)
        }

        fn programme(&mut self, _: &str, programme: Programme) {
            self.programmes.push(programme);
        }
    }

    fn kept(input: impl Read) -> Kept {
        let mut kept = Kept::default();
        read(input, &mut kept).unwrap();
        kept
    }

    const GUIDE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE tv SYSTEM "xmltv.dtd">
<tv generator-info-name="test">
  <channel id="bbc1.uk">
    <display-name lang="en">BBC One</display-name>
    <icon src="http://logo/bbc1.png"/>
  </channel>
  <programme start="20240131200000 +0000" stop="20240131210000 +0000" channel="bbc1.uk">
    <title lang="en">News &amp; Weather</title>
    <desc lang="en">The latest.</desc>
    <category>News</category>
    <credits><actor>Someone</actor></credits>
  </programme>
  <programme start="20240131210000 +0100" stop="20240131220000 +0100" channel="other">
    <title>Skipped</title>
  </programme>
  <programme start="20240131210000" stop="20240131213000" channel="bbc1.uk">
    <title><![CDATA[Film]]></title>
    <category lang="en">Sport</category>
    <category lang="en">Football</category>
    <category lang="en">sport</category>
  </programme>
</tv>"#;

    #[test]
    fn channels_and_the_programmes_wanted_are_read() {
        let mut kept = Kept { only: Some("bbc1.uk"), ..Kept::default() };
        read(GUIDE.as_bytes(), &mut kept).unwrap();
        assert_eq!(kept.channels, [("bbc1.uk".into(), vec!["BBC One".into()])]);
        let [news, film] = &kept.programmes[..] else { panic!("{:?}", kept.programmes) };
        assert_eq!((news.title.as_str(), news.description.as_deref()), ("News & Weather", Some("The latest.")));
        assert_eq!((news.category.as_deref(), news.start), (Some("News"), 1_706_731_200));
        assert_eq!((film.title.as_str(), film.description.as_deref()), ("Film", None));
        // Every category, once each.
        assert_eq!(film.category.as_deref(), Some("Sport, Football"));
    }

    #[test]
    fn times_are_read_however_theyre_written() {
        assert_eq!(time("20240131200000 +0000"), Some(1_706_731_200));
        assert_eq!(time("20240131200000 +0100"), Some(1_706_727_600));
        assert_eq!(time("202401312000"), Some(1_706_731_200));
        assert_eq!(time("20240131200000-0500"), Some(1_706_749_200));
        assert_eq!(time("20240131200000 +01:30"), Some(1_706_725_800));
        assert_eq!(time("20240131200000 GMT"), Some(1_706_731_200));
        assert_eq!(time("19700101000000"), Some(0));
        assert_eq!(time("20240229000000"), Some(1_709_164_800));
        for wrong in ["garbage", "", "20230229000000", "20241301000000", "20240131250000"] {
            assert_eq!(time(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn mistakes_dont_stop_the_rest() {
        let programme = |title: &str| {
            format!(r#"<programme start="20240131200000" stop="20240131210000" channel="a">{title}</programme>"#)
        };
        let text = [
            programme("<title>Q&A: Tom & Jerry</title><desc>a<br>b</desc><category>x</category>"),
            programme("<title>Caf&eacute;&nbsp;&#39;s &unknown;</title></b>"),
            programme("<title>Ant &amp;amp; Dec&amp;#39;s</title>"),
            programme(""),
            r#"<programme start="20240131200000" channel="a"><title>No end</title></programme>"#.into(),
            r#"<channel id="b"/>"#.into(),
            programme("<title>Last</title>"),
            r#"<programme start="20240131200000" stop="20240131210000" channel="a"><title>Cut o"#.into(),
        ]
        .concat();
        let kept = kept(text.as_bytes());
        let titles: Vec<_> = kept.programmes.iter().map(|p| p.title.as_str()).collect();
        assert_eq!(titles, ["Q&A: Tom & Jerry", "Café\u{a0}'s &unknown;", "Ant & Dec's", "", "Last", ""]);
        assert_eq!(kept.channels.len(), 1);
    }

    #[test]
    fn other_alphabets_and_encodings_are_read() {
        // A piece at a time, so letters are cut in half.
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> {
            fn read(&mut self, into: &mut [u8]) -> Result<usize> {
                let count = self.0.len().min(1);
                into[..count].copy_from_slice(&self.0[..count]);
                self.0 = &self.0[count..];
                Ok(count)
            }
        }
        let start = br#"<programme start="20240131200000" stop="20240131210000" channel="a"><title>"#;
        let end = b"</title></programme>";
        let russian = [&start[..], "Новости €".as_bytes(), end].concat();
        assert_eq!(kept(Slow(&russian)).programmes[0].title, "Новости €");
        let latin = [&start[..], b"Caf\xE9 \xFCber", end].concat();
        assert_eq!(kept(Slow(&latin)).programmes[0].title, "Café über");
        assert_eq!(kept(&latin[..]).programmes[0].title, "Café über");
    }
}
