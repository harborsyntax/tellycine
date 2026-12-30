//! Adding a playlist from what a phone sent. It's read first, so a mistake is known on the phone and
//! nothing that doesn't work is added.

use phone::Form;
use playlists::private::hide;
use std::path::Path;
use store::file::Named;
use store::refresh::{self, Fetched, SAVED};
use store::{Playlist, Store};
use stream::http::Closer;

/// A playlist to add, and whether its name was typed or made up.
struct New {
    named: Named,
    given: bool,
}

fn is_link(text: &str) -> bool {
    let text = text.to_lowercase();
    ["http://", "https://"].iter().any(|start| text.strip_prefix(start).is_some_and(|rest| !rest.is_empty()))
}

/// The name of a server, from its address.
fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let place = rest.split(['/', '?']).next().unwrap_or_default();
    let place = place.rsplit('@').next().unwrap_or_default();
    place.split(':').next().unwrap_or_default()
}

fn read(form: &Form) -> Result<New, String> {
    let name = form.get("name");
    if name.contains("://") {
        return Err("The name can't be an address.".into());
    }
    let guides: Vec<String> = form.all("guide").into_iter().map(str::to_owned).collect();
    if !guides.iter().all(|guide| is_link(guide)) {
        return Err("A guide link has to start with http:// or https://.".into());
    }
    let (address, login, own) = match (form.get("type"), &form.file) {
        ("file", None) => return Err("Choose a playlist file.".into()),
        ("file", Some(file)) => {
            let name = form.get("filename").rsplit(['/', '\\']).next().unwrap_or_default();
            let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
            (format!("{SAVED}{}", file.display()), None, name)
        }
        ("m3u", _) => {
            let link = form.get("url");
            if !is_link(link) {
                return Err("The playlist link has to start with http:// or https://.".into());
            }
            (link.to_owned(), None, host(link))
        }
        _ => {
            let (server, username, password) = (form.get("server"), form.get("username"), form.get("password"));
            for (value, what) in [(server, "server's address"), (username, "username"), (password, "password")] {
                if value.is_empty() {
                    return Err(format!("Type the {what}."));
                }
            }
            (server.to_owned(), Some((username.to_owned(), password.to_owned())), host(server))
        }
    };
    let given = !name.is_empty();
    let name = [name, own, "Playlist"].into_iter().find(|name| !name.is_empty()).unwrap_or_default();
    // One line, as it's shown in lists.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Ok(New { named: Named { name, address, login, guides, combine: form.get("combine") == "1" }, given })
}

/// A name that isn't taken, for a playlist that wasn't given one.
fn free(name: &str, taken: &[String]) -> String {
    let numbered = (2..).map(|n| format!("{name} ({n})"));
    std::iter::once(name.to_owned()).chain(numbered).find(|name| !taken.contains(name)).unwrap_or_default()
}

/// A playlist that's been added.
pub struct Added {
    pub id: i64,
    pub name: String,
    pub channels: usize,
}

/// Reads a playlist from its provider, and adds it to the database in `file` if that works.
pub fn add(form: &Form, file: &Path, now: i64) -> Result<Added, String> {
    let New { mut named, given } = read(form)?;
    let playlist = Playlist::new(&named);
    let found = refresh::fetch(&playlist, &Closer::default()).map_err(|why| {
        let why = hide(&why, &playlist.secrets());
        format!("It couldn't be read: {why}. Check what you typed, and try again.")
    })?;
    if found.channels.is_empty() {
        return Err("There are no live channels in it.".into());
    }
    if let Some(sent) = &form.file {
        let kept = file.with_file_name(format!("playlist-{now}.m3u"));
        std::fs::rename(sent, &kept).map_err(|e| format!("The file couldn't be kept: {}.", e.kind()))?;
        named.address = format!("{SAVED}{}", kept.display());
    }
    save(named, given, &found, file, now).map_err(|e| format!("It couldn't be saved: {e}."))
}

fn save(mut named: Named, given: bool, found: &Fetched, file: &Path, now: i64) -> store::Result<Added> {
    let mut store = Store::open(file)?;
    let others = store.playlists()?.into_iter().filter(|p| p.address != named.address || p.login != named.login);
    if !given {
        named.name = free(&named.name, &others.map(|p| p.name).collect::<Vec<_>>());
    }
    let id = store.add(&named, found, now)?;
    // Channels that were only there to test with.
    for test in store.playlists()?.iter().filter(|p| p.address == crate::library::TEST) {
        store.remove(test.id)?;
    }
    Ok(Added { id, name: named.name, channels: found.channels.len() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(text: &str) -> Form {
        Form::read(text, None)
    }

    fn named(text: &str) -> Named {
        let Ok(new) = read(&form(text)) else { panic!("it's fine") };
        new.named
    }

    fn wrong(text: &str) -> String {
        read(&form(text)).err().expect("it's wrong")
    }

    #[test]
    fn each_kind_of_playlist_is_read() {
        let login = named("type=xtream&server=http://tv.example:8080&username=me&password=a%26b&url=ignored");
        assert_eq!((login.name.as_str(), login.address.as_str()), ("tv.example", "http://tv.example:8080"));
        assert!(login.login == Some(("me".into(), "a&b".into())) && !login.combine);
        let link =
            named("type=m3u&url=https://me:x@h/list.m3u&name=++My++TV&guide=http://g/1&guide=http://g/2&combine=1");
        assert_eq!((link.name.as_str(), link.guides.len(), link.combine), ("My TV", 2, true));
        let file = Form::read("type=file&filename=my.list.m3u", Some("/tmp/x".into()));
        let file = read(&file).ok().unwrap();
        assert_eq!(
            (file.named.name.as_str(), file.named.address.as_str(), file.given),
            ("my.list", "file:///tmp/x", false)
        );
    }

    #[test]
    fn mistakes_are_put_plainly() {
        assert_eq!(wrong("type=xtream&server=h&username=me"), "Type the password.");
        assert_eq!(wrong("type=xtream&username=me"), "Type the server's address.");
        assert_eq!(
            wrong("type=m3u&url=file:///etc/passwd"),
            "The playlist link has to start with http:// or https://."
        );
        assert!(wrong("type=m3u&url=http://h/x&guide=nonsense").starts_with("A guide link"));
        assert_eq!(wrong("type=file"), "Choose a playlist file.");
        assert_eq!(wrong("type=m3u&url=http://h/x&name=http://h/x"), "The name can't be an address.");
    }

    #[test]
    fn made_up_names_arent_used_twice() {
        let taken = ["h".to_owned(), "h (2)".to_owned()];
        assert_eq!((free("h", &taken), free("g", &taken)), ("h (3)".into(), "g".into()));
        assert_eq!(
            (host("http://a:b@h.example:80/x"), host("h.example:80"), host("h?x")),
            ("h.example", "h.example", "h")
        );
    }

    #[test]
    fn a_file_is_kept_once_it_works() {
        let folder = std::env::temp_dir().join(format!("tellycine-adding-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (db, sent) = (folder.join("test.db"), folder.join("upload.part"));
        let form = Form::read("type=file&filename=Mine.m3u", Some(sent.clone()));
        std::fs::write(&sent, "<html>").unwrap();
        assert!(add(&form, &db, 5).is_err());
        std::fs::write(&sent, "#EXTM3U\n#EXTINF:-1,One\nhttp://h/1.ts\n#EXTINF:-1,Two\nhttp://h/2.ts\n").unwrap();
        let added = add(&form, &db, 5).ok().unwrap();
        let kept = Store::open(&db).unwrap().lineup().unwrap().channels.len();
        assert_eq!((added.name.as_str(), added.channels, kept), ("Mine", 2, 2));
        assert!(folder.join("playlist-5.m3u").exists() && !sent.exists());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
