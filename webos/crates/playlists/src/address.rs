//! What an address says about itself.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Live,
    Movie,
    Series,
}

const FILMS: [&str; 10] = ["mp4", "mkv", "avi", "mov", "m4v", "wmv", "flv", "webm", "mpg", "mpeg"];

/// Whether an M3U entry is a channel. Files made from an Xtream server have `/movie/` and `/series/`
/// in the address, which is by far the most common case.
pub fn kind(address: &str) -> Kind {
    let lower = address.to_lowercase();
    if lower.contains("/movie/") {
        return Kind::Movie;
    }
    if lower.contains("/series/") {
        return Kind::Series;
    }
    if FILMS.contains(&extension(&lower)) { Kind::Movie } else { Kind::Live }
}

fn extension(address: &str) -> &str {
    let path = address.split(['?', '#']).next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or_default();
    file.rsplit_once('.').map_or("", |(_, extension)| extension)
}

/// Whether it's an HLS playlist, by its name.
pub fn is_hls(address: &str) -> bool {
    ["m3u8", "m3u"].contains(&extension(&address.to_lowercase()))
}

/// Percent-encodes everything but the characters that are safe anywhere in an address.
pub fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b".-*_".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

/// Undoes percent-encoding, and `+` for a space. What isn't valid is left as it is.
pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[at], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(byte)) => {
                out.push(byte);
                at += 2;
            }
            (b'+', _) => out.push(b' '),
            (byte, _) => out.push(byte),
        }
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn films_and_series_are_told_from_channels() {
        assert_eq!(kind("http://h:80/series/u/p/123.mkv"), Kind::Series);
        assert_eq!(kind("http://h:80/u/p/123"), Kind::Live);
        assert_eq!(kind("http://a/b/c.mp4"), Kind::Movie);
        assert_eq!(kind("http://host/movie/u/p/55.mkv"), Kind::Movie);
        assert_eq!(kind("http://host/live/u/p/1.ts?x=a.mp4"), Kind::Live);
        assert!(is_hls("http://h/live/1.M3U8?token=x.ts") && !is_hls("http://h.m3u8/live/1.ts"));
    }

    #[test]
    fn encoding_goes_there_and_back() {
        assert_eq!(encode("us er+p@ss/é"), "us%20er%2Bp%40ss%2F%C3%A9");
        assert_eq!(decode("us%20er%2Bp%40ss%2F%C3%A9"), "us er+p@ss/é");
        assert_eq!(decode("a+b%zz%4"), "a b%zz%4");
    }
}
