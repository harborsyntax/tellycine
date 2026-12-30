//! `playlists.txt`, a way to add playlists from a computer. One a line:
//!
//! ```text
//! My provider = http://example.com/get.php?username=me&password=secret&type=m3u_plus
//! Another = http://example.com:8080 me secret
//! ```
//!
//! Links to guides can follow, for use in place of the provider's own.

#[derive(Clone, PartialEq)]
pub struct Named {
    pub name: String,
    pub address: String,
    pub login: Option<(String, String)>,
    pub guides: Vec<String>,
    /// Use the provider's own guides as well.
    pub combine: bool,
}

/// The playlists in the file, and the numbers of any lines that aren't one.
pub fn read(text: &str) -> (Vec<Named>, Vec<usize>) {
    let (mut playlists, mut wrong) = (Vec::new(), Vec::new());
    for (i, line) in text.trim_start_matches('\u{feff}').lines().map(str::trim).enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let playlist = line.split_once('=').and_then(|(name, rest)| {
            let mut words: Vec<&str> = rest.split_whitespace().collect();
            let name = name.trim();
            // Names are shown and logged, so one that's really an address isn't taken.
            if name.is_empty() || name.contains("://") {
                return None;
            }
            let mut links = Vec::new();
            while let Some(link) = words.pop_if(|word| word.contains("://")) {
                links.insert(0, link.to_owned());
            }
            let name = name.to_owned();
            match words[..] {
                [] if !links.is_empty() => {
                    Some(Named { name, address: links.remove(0), login: None, guides: links, combine: false })
                }
                [server, username, password] => {
                    let login = Some((username.into(), password.into()));
                    Some(Named { name, address: server.into(), login, guides: links, combine: false })
                }
                _ => None,
            }
        });
        match playlist {
            Some(playlist) => playlists.push(playlist),
            None => wrong.push(i + 1),
        }
    }
    (playlists, wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_logins_are_read_and_mistakes_pointed_out() {
        let (playlists, wrong) = read(
            "\u{feff}# mine\r\n\r\nOne = http://h/get.php?username=a&password=b\r\nTwo Three = h:8080  me  s=cret\r\n\
             http://h/x?a=b\r\nFour = nothing\r\nFive\r\n",
        );
        assert_eq!(playlists.len(), 2);
        assert_eq!(playlists[0].address, "http://h/get.php?username=a&password=b");
        assert!(playlists[1].login == Some(("me".into(), "s=cret".into())) && playlists[1].name == "Two Three");
        assert_eq!(wrong, [5, 6, 7]);
    }

    #[test]
    fn guides_can_follow() {
        let (playlists, wrong) = read(
            "A = http://h/list.m3u http://g/1.xml https://g/2.xml.gz\nB = http://h:80 me secret http://g/1.xml\n\
             C = http://h/list.m3u\nD = http://h me http://g/1.xml",
        );
        assert_eq!(playlists[0].address, "http://h/list.m3u");
        assert_eq!(playlists[0].guides, ["http://g/1.xml", "https://g/2.xml.gz"]);
        assert_eq!((playlists[1].address.as_str(), playlists[1].guides.len()), ("http://h:80", 1));
        assert!(playlists[1].login.is_some() && playlists[2].guides.is_empty());
        assert_eq!(wrong, [4]);
    }
}
