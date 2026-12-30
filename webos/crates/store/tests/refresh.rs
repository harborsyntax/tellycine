//! Refreshes playlists from a server on this computer.

use flate2::{Compression, write::GzEncoder};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use store::refresh::{Fetched, fetch};
use store::{Playlist, file};
use stream::http::Closer;

/// Answers every request by the first of `pages` whose text is in it, or with "not found".
fn serve(pages: Vec<(&'static str, Vec<u8>)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut socket = socket.unwrap();
            let mut request = String::new();
            let mut lines = BufReader::new(socket.try_clone().unwrap());
            while !request.ends_with("\r\n\r\n") {
                lines.read_line(&mut request).unwrap();
            }
            let page = pages.iter().find(|(part, _)| request.contains(part));
            let (status, body) = page.map_or(("404 Not Found", &b""[..]), |(_, body)| ("200 OK", body));
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len());
            let _ = socket.write_all(head.as_bytes()).and_then(|()| socket.write_all(body));
        }
    });
    address
}

fn playlist(line: &str) -> Playlist {
    let (mut named, wrong) = file::read(line);
    assert!(wrong.is_empty());
    Playlist::new(&named.remove(0))
}

fn get(line: &str) -> Result<Fetched, String> {
    fetch(&playlist(line), &Closer::default())
}

const LIST: &str = "#EXTM3U url-tvg=\"http://guide\" catchup=\"shift\" catchup-days=\"3\"
#EXTINF:-1 tvg-id=\"One.UK\" tvg-chno=\"7\" group-title=\"News\",One
http://h/live/1.ts
#EXTINF:-1 group-title=\"Films\",Film
http://h/movie/2.mkv
#EXTINF:-1 catchup=\"default\" catchup-days=\"1\",Two
http://h/live/2.ts|User-Agent=X
";

fn xtream() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("action=get_live_categories", br#"[{"category_id":"9","category_name":"Empty"},{"category_id":5,"category_name":"News"},
            {"category_id":"6","category_name":"Sport"}]"#.to_vec()),
        ("action=get_live_streams", br#"[{"stream_id":1,"num":10,"name":"A","category_id":"6"},
            {"stream_id":2,"num":11,"name":"B","category_id":"5","epg_channel_id":"B.uk","tv_archive":1,"tv_archive_duration":5},
            {"stream_id":3,"name":"C","category_id":"77"}]"#.to_vec()),
        ("username=me&password=s%40c", br#"{"user_info":{"auth":1,"max_connections":"1"}}"#.to_vec()),
        ("player_api.php", br#"{"user_info":{"auth":0}}"#.to_vec()),
    ]
}

#[test]
fn an_xtream_login_gives_channels_in_order_with_their_categories() {
    let server = serve(xtream());
    let got = get(&format!("Mine = {server} me s@c")).unwrap();
    assert_eq!(got.categories, ["News", "Sport"]);
    let channels: Vec<_> = got.channels.iter().map(|c| (c.name.as_str(), c.number, c.category)).collect();
    assert_eq!(channels, [("A", Some(10), Some(1)), ("B", Some(11), Some(0)), ("C", None, None)]);
    assert_eq!(got.channels[1].source.address, format!("http://{server}/live/me/s%40c/2.ts"));
    assert_eq!((got.channels[1].guide_id.as_deref(), got.channels[1].catchup.days), (Some("b.uk"), Some(5)));
    assert_eq!(got.connections, Some(1));
    assert!(get(&format!("Mine = {server} me wrong")).err().unwrap().contains("login"));
}

#[test]
fn an_m3u_link_uses_the_xtream_api_where_there_is_one() {
    let server = serve(xtream());
    let link = |server: &str| format!("Mine = http://{server}/get.php?username=me&password=s%40c&type=m3u_plus");
    assert_eq!(get(&link(&server)).unwrap().channels.len(), 3);

    let server = serve(vec![("get.php", LIST.into())]);
    let got = get(&link(&server)).unwrap();
    assert_eq!(got.channels.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["One", "Two"]);
}

#[test]
fn an_m3u_file_gives_its_channels_and_nothing_else() {
    let server = serve(vec![("list.m3u", LIST.into()), ("page", b"<html>\n<p>Sorry\n".to_vec())]);
    let got = get(&format!("Mine = http://{server}/list.m3u")).unwrap();
    assert_eq!(got.categories, ["News", "Uncategorised"]);
    assert_eq!(got.guides, ["http://guide"]);
    let [one, two] = &got.channels[..] else { panic!("{}", got.channels.len()) };
    assert_eq!((one.number, one.guide_id.as_deref()), (Some(7), Some("one.uk")));
    assert_eq!((one.catchup.kind.as_deref(), one.catchup.days), (Some("shift"), Some(3)));
    assert_eq!((two.catchup.kind.as_deref(), two.catchup.days), (Some("default"), Some(1)));
    assert_eq!(two.source.user_agent.as_deref(), Some("X"));
    assert_ne!(one.id, two.id);
    let again = get(&format!("Mine = http://{server}/list.m3u")).unwrap();
    assert_eq!(again.channels[0].id, one.id);

    assert_eq!(get(&format!("Mine = http://{server}/page")).err().unwrap(), "that isn't a playlist");
    assert_eq!(get(&format!("Mine = http://{server}/nothing")).err().unwrap(), "the server answered 404");
}

#[test]
fn a_zipped_playlist_is_unzipped() {
    let mut zip = GzEncoder::new(Vec::new(), Compression::fast());
    zip.write_all(LIST.as_bytes()).unwrap();
    let server = serve(vec![("list.m3u.gz", zip.finish().unwrap())]);
    assert_eq!(get(&format!("Mine = http://{server}/list.m3u.gz")).unwrap().channels.len(), 2);
}

#[test]
fn a_playlist_can_be_a_file() {
    let file = std::env::temp_dir().join(format!("tellycine-list-{}.m3u", std::process::id()));
    std::fs::write(&file, LIST).unwrap();
    let line = format!("A = file://{}", file.display());
    let found = get(&line).unwrap();
    assert_eq!(found.channels[0].name, "One");
    std::fs::remove_file(file).unwrap();
    assert!(get(&line).err().unwrap().starts_with("the playlist's file couldn't be opened"));
}
