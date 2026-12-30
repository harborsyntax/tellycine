//! Keeps addresses and logins out of the log and off the screen.

/// Parts of an address that say nothing about whose it is.
const HARMLESS: [&str; 13] = [
    "http",
    "https",
    "live",
    "get.php",
    "player_api.php",
    "xmltv.php",
    "m3u_plus",
    "username",
    "password",
    "type",
    "output",
    "m3u8",
    "index.m3u8",
];

/// Takes addresses out of a text: whole ones, and any part of `address` that turns up alone.
pub fn hide(text: &str, address: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let start = rest[..at].rfind(|c: char| !c.is_ascii_alphanumeric()).map_or(0, |i| {
            // Past the whole of the character, which may be longer than a byte.
            i + rest[i..].chars().next().map_or(1, char::len_utf8)
        });
        let end = rest[at..].find(|c: char| c == '"' || c.is_whitespace()).map_or(rest.len(), |i| at + i);
        out += &rest[..start];
        out += "(address)";
        rest = &rest[end..];
    }
    out += rest;
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    let mut parts: Vec<&str> = address
        .split(['/', '?', '&', '=', ':', '@', '|', ' '])
        .filter(|p| p.len() >= 3 && !HARMLESS.contains(p))
        .collect();
    parts.sort_by_key(|p| std::cmp::Reverse(p.len()));
    parts.iter().fold(out, |text, part| text.replace(part, "(hidden)"))
}

#[cfg(test)]
mod tests {
    use super::hide;

    #[test]
    fn addresses_and_logins_are_taken_out() {
        let address = "http://tv.example:80/live/viewer/s3cret/1234.ts";
        let said = r#"{"uri":"http://tv.example:80/live/viewer/s3cret/1234.ts","b":"https://other/x y","c":"path viewer/s3cret","w":1920}"#;
        assert_eq!(
            hide(said, address),
            r#"{"uri":"(address)","b":"(address) y","c":"path (hidden)/(hidden)","w":1920}"#
        );
        assert_eq!(hide("café“http://x/y” z", "http://h/ab/cde"), "café“(address) z");
    }
}
