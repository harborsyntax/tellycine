//! A page for adding a playlist from a phone on the same network. The TV serves it for as long as it's
//! showing the address, which has a code in it that changes each time: without that there's nothing to
//! see or send.

mod page;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The largest form, and the largest playlist file.
const FORM: u64 = 64 * 1024;
const FILE: u64 = 256 * 1024 * 1024;
const HEAD: u64 = 32 * 1024;
/// How many may be connected at once, how long each may take over saying what it wants, and how long
/// it may be quiet.
const CONNECTIONS: usize = 6;
const PATIENCE: Duration = Duration::from_secs(15);
const QUIET: Duration = Duration::from_secs(10);

/// What the phone sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    fields: Vec<(String, String)>,
    /// The playlist file that came with it, where it's been saved. It's deleted afterwards unless
    /// it's moved.
    pub file: Option<PathBuf>,
}

impl Form {
    /// Reads "name=value&name=value", as browsers send forms.
    pub fn read(text: &str, file: Option<PathBuf>) -> Form {
        Form { fields: decode(text), file }
    }

    /// A field without the spaces around it, or nothing if it isn't there.
    pub fn get(&self, name: &str) -> &str {
        self.fields.iter().find(|(n, _)| n == name).map_or("", |(_, value)| value.trim())
    }

    /// Everything filled in under a name that's used more than once.
    pub fn all(&self, name: &str) -> Vec<&str> {
        let with = self.fields.iter().filter(|(n, _)| n == name);
        with.map(|(_, value)| value.trim()).filter(|value| !value.is_empty()).collect()
    }
}

/// What came of it: what to say if it was added, or what was wrong.
pub type Answer = Result<String, String>;

pub struct Server {
    /// What to open on the phone.
    pub address: String,
    done: Arc<AtomicBool>,
}

struct Shared {
    code: String,
    folder: PathBuf,
    answer: Box<dyn Fn(Form) -> Answer + Send + Sync>,
    connected: AtomicUsize,
}

impl Server {
    /// Starts serving at this TV's address on the network. Files are put in `folder` for `answer`, which
    /// can take its time: the phone waits.
    pub fn start(
        host: Ipv4Addr,
        folder: &Path,
        answer: impl Fn(Form) -> Answer + Send + Sync + 'static,
    ) -> Result<Server, String> {
        let listener = TcpListener::bind((host, 0)).map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let shared = Arc::new(Shared {
            code: code()?,
            folder: folder.into(),
            answer: Box::new(answer),
            connected: AtomicUsize::new(0),
        });
        let address = format!("http://{host}:{port}/{}", shared.code);
        let done = Arc::new(AtomicBool::new(false));
        let stop = done.clone();
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((socket, _)) => connect(socket, &shared),
                    Err(_) => std::thread::sleep(Duration::from_millis(30)),
                }
            }
        });
        Ok(Server { address, done })
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
    }
}

/// Eight letters and digits that aren't easily mistaken for each other.
fn code() -> Result<String, String> {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut random = [0; 8];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut from| from.read_exact(&mut random));
    read.map_err(|e| e.to_string())?;
    Ok(random.iter().map(|byte| char::from(LETTERS[usize::from(byte % 32)])).collect())
}

fn connect(socket: TcpStream, shared: &Arc<Shared>) {
    if shared.connected.load(Ordering::Relaxed) >= CONNECTIONS {
        return;
    }
    shared.connected.fetch_add(1, Ordering::Relaxed);
    let shared = shared.clone();
    std::thread::spawn(move || {
        let _ = serve(&socket, &shared);
        shared.connected.fetch_sub(1, Ordering::Relaxed);
    });
}

struct Request {
    method: String,
    path: String,
    query: String,
    length: u64,
}

/// Reads what's wanted. `None` if it doesn't come to anything.
fn request(from: &mut impl BufRead) -> Option<Request> {
    let started = Instant::now();
    let mut from = from.take(HEAD);
    let mut line = || {
        let mut line = String::new();
        let ended = from.read_line(&mut line).ok()? > 0 && line.ends_with('\n');
        (ended && started.elapsed() < PATIENCE).then(|| line.trim_end().to_owned())
    };
    let first = line()?;
    let mut words = first.split(' ');
    let (method, target) = (words.next()?.to_owned(), words.next()?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let (path, query) = (path.to_owned(), query.to_owned());
    let mut length = 0;
    loop {
        let line = line()?;
        if line.is_empty() {
            return Some(Request { method, path, query, length });
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().ok()?;
        }
    }
}

fn serve(socket: &TcpStream, shared: &Shared) -> std::io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(QUIET))?;
    socket.set_write_timeout(Some(QUIET))?;
    let mut from = BufReader::new(socket);
    let Some(request) = request(&mut from) else { return Ok(()) };
    let Some(rest) = request.path.strip_prefix('/').and_then(|path| path.strip_prefix(shared.code.as_str())) else {
        return reply(socket, "403 Forbidden", &page::expired());
    };
    let answer = match (request.method.as_str(), rest) {
        ("GET", "" | "/") => return reply(socket, "200 OK", &page::form(&shared.code)),
        ("POST", "/add") if request.length <= FORM => {
            let mut body = vec![0; request.length as usize];
            from.read_exact(&mut body)?;
            (shared.answer)(Form::read(&String::from_utf8_lossy(&body), None))
        }
        // The file is all there is to it, with the rest of the form in the address.
        ("POST", "/file") if request.length <= FILE => {
            let file = Saved(shared.folder.join(unique()));
            let saved = save(&mut from, &file.0, request.length);
            saved
                .map_err(|e| format!("The file couldn't be saved: {}.", e.kind()))
                .and_then(|()| (shared.answer)(Form::read(&request.query, Some(file.0.clone()))))
        }
        ("POST", "/add" | "/file") => {
            return reply(socket, "413 Payload Too Large", &page::failed(&shared.code, "That's too big to send."));
        }
        _ => return reply(socket, "404 Not Found", &page::expired()),
    };
    match answer {
        Ok(what) => reply(socket, "200 OK", &page::added(&shared.code, &what)),
        Err(why) => reply(socket, "400 Bad Request", &page::failed(&shared.code, &why)),
    }
}

fn reply(mut to: &TcpStream, status: &str, page: &str) -> std::io::Result<()> {
    write!(
        to,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{page}",
        page.len()
    )?;
    to.flush()
}

/// A file that's deleted afterwards, unless it's been moved.
struct Saved(PathBuf);

impl Drop for Saved {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    format!("upload-{time}-{}.part", COUNT.fetch_add(1, Ordering::Relaxed))
}

fn save(from: &mut impl Read, to: &Path, length: u64) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    // Playlists hold logins, so they're for the app alone.
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
    let copied = std::io::copy(&mut from.take(length), &mut file)?;
    if copied == length { Ok(()) } else { Err(std::io::ErrorKind::UnexpectedEof.into()) }
}

fn decode(text: &str) -> Vec<(String, String)> {
    let plain = |text: &str| {
        let (bytes, mut at, mut out) = (text.as_bytes(), 0, Vec::new());
        while at < bytes.len() {
            let hex = text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok());
            match (bytes[at], hex) {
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
    };
    let pairs = text.split('&').filter(|pair| !pair.is_empty());
    pairs.map(|pair| pair.split_once('=').unwrap_or((pair, ""))).map(|(n, v)| (plain(n), plain(v))).collect()
}
