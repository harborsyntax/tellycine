//! Talks to the page's server as a phone would.

use phone::{Form, Server};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The forms that came, each with what was in its file.
type Got = Arc<Mutex<Vec<(Form, Option<String>)>>>;

struct Try {
    server: Server,
    got: Got,
    folder: std::path::PathBuf,
}

impl Try {
    fn new(name: &str) -> Try {
        let folder = std::env::temp_dir().join(format!("tellycine-phone-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let kept = got.clone();
        let answer = move |form: Form| {
            let name = form.get("name").to_owned();
            let file = form.file.as_ref().map(|file| std::fs::read_to_string(file).unwrap());
            kept.lock().unwrap().push((form, file));
            if name.is_empty() { Err("It needs a <name>".into()) } else { Ok(format!("{name} & co.")) }
        };
        Try { server: Server::start(Ipv4Addr::LOCALHOST, &folder, answer).unwrap(), got, folder }
    }

    fn host(&self) -> &str {
        self.server.address.strip_prefix("http://").unwrap().split('/').next().unwrap()
    }

    fn code(&self) -> &str {
        self.server.address.rsplit('/').next().unwrap()
    }

    fn ask(&self, request: &str) -> String {
        let mut socket = TcpStream::connect(self.host()).unwrap();
        socket.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = socket.read_to_string(&mut answer);
        answer
    }

    fn post(&self, path: &str, body: &str) -> String {
        self.ask(&format!("POST /{}/{path} HTTP/1.1\r\ncontent-length: {}\r\n\r\n{body}", self.code(), body.len()))
    }
}

impl Drop for Try {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn the_page_needs_the_code_from_the_tv() {
    let t = Try::new("code");
    assert_eq!(t.code().len(), 8);
    let page = t.ask(&format!("GET /{} HTTP/1.1\r\n\r\n", t.code()));
    assert!(page.starts_with("HTTP/1.1 200 OK\r\n") && page.contains(&format!("action=\"/{}/add\"", t.code())));
    for wrong in ["/", "/aaaaaaaa", "/aaaaaaaa/add", "/favicon.ico"] {
        assert!(t.ask(&format!("GET {wrong} HTTP/1.1\r\n\r\n")).starts_with("HTTP/1.1 403"), "{wrong}");
    }
    assert!(t.ask("POST /aaaaaaaa/add HTTP/1.1\r\nContent-Length: 6\r\n\r\nname=x").starts_with("HTTP/1.1 403"));
    assert!(t.got.lock().unwrap().is_empty());
}

#[test]
fn a_form_is_read_and_answered() {
    let t = Try::new("form");
    let answer = t.post("add", "name=My+TV&password=a%26b%3D%C3%A9%zz&guide=http%3A%2F%2Fa&guide=&guide=+b+");
    assert!(answer.starts_with("HTTP/1.1 200 OK") && answer.contains("My TV &amp; co."), "{answer}");
    let got = t.got.lock().unwrap().remove(0).0;
    assert_eq!((got.get("name"), got.get("password"), got.get("missing")), ("My TV", "a&b=é%zz", ""));
    assert_eq!((got.all("guide"), &got.file), (vec!["http://a", "b"], &None));
    let answer = t.post("add", "name=");
    assert!(answer.starts_with("HTTP/1.1 400") && answer.contains("It needs a &lt;name&gt;"), "{answer}");
}

#[test]
fn a_file_comes_with_the_form_and_goes_afterwards() {
    let t = Try::new("file");
    let answer = t.post("file?name=Mine&filename=list.m3u", "#EXTM3U\n");
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let (form, file) = t.got.lock().unwrap().remove(0);
    assert_eq!((form.get("filename"), file.as_deref()), ("list.m3u", Some("#EXTM3U\n")));
    // Cut short, it isn't used.
    let code = t.code();
    let mut socket = TcpStream::connect(t.host()).unwrap();
    write!(socket, "POST /{code}/file?name=x HTTP/1.1\r\nContent-Length: 100\r\n\r\n#EXT").unwrap();
    socket.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = String::new();
    socket.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    assert!(t.got.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&t.folder).unwrap().count(), 0);
}

#[test]
fn what_makes_no_sense_or_is_too_big_is_turned_away() {
    let t = Try::new("wrong");
    let big = format!("POST /{}/add HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n", t.code());
    assert!(t.ask(&big).starts_with("HTTP/1.1 413"));
    assert!(t.ask(&format!("DELETE /{} HTTP/1.1\r\n\r\n", t.code())).starts_with("HTTP/1.1 404"));
    let long = format!("GET /{} HTTP/1.1\r\nx: {}\r\n\r\n", t.code(), "x".repeat(40_000));
    assert_eq!(t.ask(&long), "");
}

#[test]
fn it_stops_when_the_tv_stops_showing_it() {
    let t = Try::new("stops");
    let host = t.host().to_owned();
    drop(t);
    std::thread::sleep(Duration::from_millis(200));
    assert!(TcpStream::connect(host).is_err());
}
