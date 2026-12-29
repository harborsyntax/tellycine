//! The test channels: `channels.txt` beside the program, one `name = address` a line. Addresses
//! usually hold a login, so nothing here puts one in the log or on the screen.

use std::path::Path;

pub struct Channel {
    pub name: String,
    pub address: String,
}

/// Public test streams, for when there's no file.
const PUBLIC: &str = "
Test pattern (Apple) = https://devstreaming-cdn.apple.com/videos/streaming/examples/img_bipbop_adv_example_ts/master.m3u8
Big Buck Bunny (Mux) = https://test-streams.mux.dev/x36xhzz/x36xhzz.m3u8
";

fn read(text: &str) -> Vec<Channel> {
    text.trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(name, address)| Channel { name: name.trim().to_owned(), address: address.trim().to_owned() })
        // Names are logged, so one that's really an address is left out.
        .filter(|c| !c.name.is_empty() && !c.name.contains("://") && c.address.contains("://"))
        .collect()
}

/// The channels in the file, and whether there were any. Without, the public ones.
pub fn load(file: &Path) -> (Vec<Channel>, bool) {
    let own = std::fs::read_to_string(file).map(|text| read(&text)).unwrap_or_default();
    if own.is_empty() { (read(PUBLIC), false) } else { (own, true) }
}

/// Takes addresses out of what the TV says before it's logged: whole ones, and any part of this
/// channel's that turns up alone.
pub fn hide(text: &str, channel: &Channel) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let start = rest[..at].rfind(|c: char| !c.is_ascii_alphanumeric()).map_or(0, |i| i + 1);
        let end = rest[at..].find(|c: char| c == '"' || c.is_whitespace()).map_or(rest.len(), |i| at + i);
        out += &rest[..start];
        out += "(address)";
        rest = &rest[end..];
    }
    out += rest;
    let address = channel.address.split_once("://").map_or("", |(_, rest)| rest);
    let mut parts: Vec<&str> = address
        .split(['/', '?', '&', '=', ':', '@'])
        .filter(|p| p.len() >= 3 && !["live", "m3u8", "index.m3u8", "master.m3u8"].contains(p))
        .collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    parts.iter().fold(out, |text, part| text.replace(part, "(hidden)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_from_notepad_is_read() {
        let channels = read(
            "\u{feff}# notes = ignored\r\n\r\nOne HD = http://tv.example/live/a/b/1.ts?x=1\r\nno address\r\n = http://x\r\nhttp://tv.example/a/b/1.ts?u = http://x\r\n",
        );
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].name, "One HD");
        assert_eq!(channels[0].address, "http://tv.example/live/a/b/1.ts?x=1");
    }

    #[test]
    fn the_public_streams_are_used_without_a_file() {
        let (channels, own) = load(Path::new("/nowhere/channels.txt"));
        assert_eq!((channels.len(), own), (2, false));
    }

    #[test]
    fn addresses_and_logins_never_reach_the_log() {
        let channel = Channel { name: "One".into(), address: "http://tv.example:80/live/james/s3cret/1234.ts".into() };
        let said = r#"{"uri":"http://tv.example:80/live/james/s3cret/1234.ts","b":"https://other/x y","c":"path james/s3cret","w":1920}"#;
        assert_eq!(
            hide(said, &channel),
            r#"{"uri":"(address)","b":"(address) y","c":"path (hidden)/(hidden)","w":1920}"#
        );
    }
}
