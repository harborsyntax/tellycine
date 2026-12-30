//! Opens a stream over HTTP or HTTPS, timing each step. Errors never include the address, which
//! usually holds a login.

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const CONNECT: Duration = Duration::from_secs(5);
const READ: Duration = Duration::from_secs(10);
const REDIRECTS: usize = 5;
/// The Android app's default, which providers are known to accept.
pub const USER_AGENT: &str = "VLC/3.0.20 LibVLC/3.0.20";

/// An address, and what to tell its server.
#[derive(Clone, Default, PartialEq)]
pub struct Source {
    pub address: String,
    /// `USER_AGENT` without.
    pub user_agent: Option<String>,
    pub referrer: Option<String>,
    /// How long to wait for the server, where it may need longer than usual.
    pub patience: Option<Duration>,
}

impl Source {
    pub fn new(address: impl Into<String>) -> Source {
        Source { address: address.into(), ..Source::default() }
    }
}

/// Which version of a file it is, in its server's own terms.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Version {
    pub etag: Option<String>,
    pub modified: Option<String>,
}

/// Closes a stream from another thread, even while it's connecting or waiting for data.
#[derive(Clone, Default)]
pub struct Closer(Arc<Mutex<(bool, Option<TcpStream>)>>);

impl Closer {
    pub fn close(&self) {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.0 = true;
        if let Some(socket) = inner.1.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    /// Drops the connection as if the server had, for testing what happens then.
    pub fn cut(&self) {
        if let Some(socket) = &self.0.lock().unwrap_or_else(|e| e.into_inner()).1 {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }

    pub fn is_closed(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).0
    }

    fn watch(&self, socket: &TcpStream) -> Result<(), String> {
        let mut inner = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if inner.0 {
            return Err("closed".into());
        }
        inner.1 = socket.try_clone().ok();
        Ok(())
    }
}

enum Socket {
    Plain(TcpStream),
    Secure(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Socket::Plain(s) => s.read(buffer),
            Socket::Secure(s) => s.read(buffer),
        }
    }
}

impl Socket {
    fn send(&mut self, request: &[u8]) -> std::io::Result<()> {
        match self {
            Socket::Plain(s) => s.write_all(request),
            Socket::Secure(s) => s.write_all(request).and_then(|()| s.flush()),
        }
    }
}

pub struct Stream {
    body: BufReader<Socket>,
    /// How much of the current chunk is left, for a server that sends in chunks.
    chunk: Option<usize>,
    /// How much is left, for a server that says how much there is.
    left: Option<u64>,
    pub kind: String,
    pub version: Version,
    /// What each step was, and how long after the start it finished.
    pub steps: Vec<(&'static str, Duration)>,
}

#[derive(Debug, PartialEq)]
struct Address {
    secure: bool,
    host: String,
    port: u16,
    path: String,
    /// The login in front of the server's name, as it goes in the request.
    login: Option<String>,
}

fn parse(address: &str) -> Result<Address, String> {
    let (scheme, rest) = address.split_once("://").ok_or("the address has no http:// in front")?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "http" => false,
        "https" => true,
        _ => return Err("only http and https addresses can be read".into()),
    };
    let rest = rest.split('#').next().unwrap_or_default();
    let (host, path) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
    let (login, host) = host.rsplit_once('@').map_or((None, host), |(login, host)| (Some(base64(login)), host));
    let port = if secure { 443 } else { 80 };
    let (host, port) = match host.rsplit_once(':') {
        Some((name, number)) if !number.contains(']') => {
            (name, number.parse().map_err(|_| "the address's port isn't a number")?)
        }
        _ => (host, port),
    };
    if host.is_empty() {
        return Err("the address has no server".into());
    }
    let path = if path.starts_with('/') { path.to_owned() } else { format!("/{path}") };
    Ok(Address { secure, host: host.to_owned(), port, path: path.replace(' ', "%20"), login })
}

/// A login for the `Authorization` header, from an address where parts may be percent-encoded.
fn base64(login: &str) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::new();
    let mut rest = login.as_bytes();
    while let [first, tail @ ..] = rest {
        let hex = tail.get(..2).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        let coded = hex.filter(|_| *first == b'%');
        bytes.push(coded.unwrap_or(*first));
        rest = if coded.is_some() { &tail[2..] } else { tail };
    }
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let all = three.iter().fold(0, |all, b| all << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * i) & 63) as usize] as char;
            out.push(if i <= three.len() { letter } else { '=' });
        }
    }
    out
}

/// Where a redirect goes, which may be written relative to where it came from.
fn follow(from: &Address, to: &str) -> String {
    let scheme = if from.secure { "https" } else { "http" };
    if to.contains("://") {
        to.to_owned()
    } else if to.starts_with("//") {
        format!("{scheme}:{to}")
    } else if to.starts_with('/') {
        format!("{scheme}://{}:{}{to}", from.host, from.port)
    } else {
        let folder = from.path.split('?').next().unwrap_or_default().rsplit_once('/').map_or("", |(f, _)| f);
        format!("{scheme}://{}:{}{folder}/{to}", from.host, from.port)
    }
}

fn certificates() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.into() };
            // Marked deprecated only for lacking post-quantum algorithms. The other choice needs far more
            // to build for the TV.
            #[expect(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("ring supports TLS 1.2 and 1.3")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// Why something failed, without anything the server's name could be in.
fn why(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        TimedOut | WouldBlock => "no answer in time".into(),
        ConnectionRefused => "the server refused the connection".into(),
        ConnectionReset | ConnectionAborted | BrokenPipe | NotConnected | UnexpectedEof => "the server hung up".into(),
        InvalidData => "the secure connection failed".into(),
        other => format!("{other:?}"),
    }
}

pub fn open(source: &Source, closer: &Closer) -> Result<Stream, String> {
    ask_for(source, closer, "")?.ok_or_else(|| "the server answered 304".into())
}

/// Opens a file that's read whole, which may come zipped. `None` if it's still the version given.
pub fn open_file(source: &Source, closer: &Closer, had: &Version) -> Result<Option<Stream>, String> {
    let mut more = "Accept-Encoding: gzip\r\n".to_owned();
    for (name, value) in [("If-None-Match", &had.etag), ("If-Modified-Since", &had.modified)] {
        if let Some(value) = value {
            more += &format!("{name}: {}\r\n", one_line(value));
        }
    }
    ask_for(source, closer, &more)
}

/// `more` is any headers to add. `None` if the server says the file hasn't changed.
fn ask_for(source: &Source, closer: &Closer, more: &str) -> Result<Option<Stream>, String> {
    let started = Instant::now();
    let mut steps = Vec::new();
    let mut address = source.address.clone();
    for _ in 0..=REDIRECTS {
        let to = parse(&address)?;
        let socket = connect(&to, closer, source.patience.unwrap_or(READ), started, &mut steps)?;
        let (body, status, headers) = ask(socket, &to, source, more)?;
        steps.push(("answered", started.elapsed()));
        let header = |name: &str| headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        match (status, header("location")) {
            (301 | 302 | 303 | 307 | 308, Some(location)) => address = follow(&to, location),
            (200 | 206, _) => {
                let chunked = header("transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"));
                let kind = header("content-type").unwrap_or_default().to_owned();
                let left = header("content-length").and_then(|v| v.parse().ok()).filter(|_| !chunked);
                let version = Version {
                    etag: header("etag").map(str::to_owned),
                    modified: header("last-modified").map(str::to_owned),
                };
                return Ok(Some(Stream { body, chunk: chunked.then_some(0), left, kind, version, steps }));
            }
            (304, _) => return Ok(None),
            _ => return Err(format!("the server answered {status}")),
        }
    }
    Err("the server kept redirecting".into())
}

fn connect(
    to: &Address,
    closer: &Closer,
    patience: Duration,
    started: Instant,
    steps: &mut Vec<(&'static str, Duration)>,
) -> Result<Socket, String> {
    let host = to.host.trim_start_matches('[').trim_end_matches(']');
    let places = (host, to.port).to_socket_addrs().map_err(|_| "the server's name wasn't found")?;
    steps.push(("found", started.elapsed()));
    let mut failure = "the server's name wasn't found".to_owned();
    let mut socket = None;
    for place in places {
        if closer.is_closed() {
            return Err("closed".into());
        }
        match TcpStream::connect_timeout(&place, CONNECT) {
            Ok(s) => {
                socket = Some(s);
                break;
            }
            Err(e) => failure = why(&e),
        }
    }
    let socket = socket.ok_or(failure)?;
    closer.watch(&socket)?;
    let _ = socket.set_nodelay(true);
    socket.set_read_timeout(Some(patience)).map_err(|e| why(&e))?;
    socket.set_write_timeout(Some(READ)).map_err(|e| why(&e))?;
    steps.push(("connected", started.elapsed()));
    if !to.secure {
        return Ok(Socket::Plain(socket));
    }
    let name = ServerName::try_from(host.to_owned()).map_err(|_| "the server's name isn't valid")?;
    let tls = ClientConnection::new(certificates(), name).map_err(|_| "the secure connection failed")?;
    Ok(Socket::Secure(Box::new(StreamOwned::new(tls, socket))))
}

type Answer = (BufReader<Socket>, u16, Vec<(String, String)>);

/// Without the line ends that would let it add headers of its own.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], "")
}

fn ask(mut socket: Socket, to: &Address, source: &Source, more: &str) -> Result<Answer, String> {
    let usual = to.port == if to.secure { 443 } else { 80 };
    let port = if usual { String::new() } else { format!(":{}", to.port) };
    let user_agent = one_line(source.user_agent.as_deref().unwrap_or(USER_AGENT));
    let mut request = format!(
        "GET {} HTTP/1.1\r\nHost: {}{port}\r\nUser-Agent: {user_agent}\r\nAccept: */*\r\nConnection: close\r\n",
        to.path, to.host
    );
    if let Some(referrer) = &source.referrer {
        request += &format!("Referer: {}\r\n", one_line(referrer));
    }
    if let Some(login) = &to.login {
        request += &format!("Authorization: Basic {login}\r\n");
    }
    request += more;
    request += "\r\n";
    socket.send(request.as_bytes()).map_err(|e| why(&e))?;
    let mut body = BufReader::with_capacity(64 * 1024, socket);
    let mut line = || -> Result<String, String> {
        let mut line = Vec::new();
        (&mut body).take(16 * 1024).read_until(b'\n', &mut line).map_err(|e| why(&e))?;
        if !line.ends_with(b"\n") {
            return Err("the server hung up".into());
        }
        Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
    };
    let status = line()?;
    let status = status.split(' ').nth(1).and_then(|s| s.parse().ok()).ok_or("the server didn't answer in HTTP")?;
    let mut headers = Vec::new();
    loop {
        let line = line()?;
        if line.is_empty() || headers.len() > 100 {
            return Ok((body, status, headers));
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
}

impl Stream {
    /// The next of the stream. 0 at its end.
    pub fn read(&mut self, buffer: &mut [u8]) -> Result<usize, String> {
        let Some(left) = self.chunk else {
            let got = self.body.read(buffer).map_err(|e| why(&e))?;
            if let Some(left) = &mut self.left {
                if got == 0 && *left > 0 && !buffer.is_empty() {
                    return Err("the server hung up".into());
                }
                *left = left.saturating_sub(got as u64);
            }
            return Ok(got);
        };
        let left = if left > 0 { left } else { self.next_chunk()? };
        if left == 0 {
            return Ok(0);
        }
        let most = left.min(buffer.len());
        let got = self.body.read(&mut buffer[..most]).map_err(|e| why(&e))?;
        if got == 0 {
            return Err("the server hung up".into());
        }
        self.chunk = Some(left - got);
        if left == got {
            let mut end = [0; 2];
            self.body.read_exact(&mut end).map_err(|e| why(&e))?;
        }
        Ok(got)
    }

    fn next_chunk(&mut self) -> Result<usize, String> {
        let mut line = String::new();
        (&mut self.body).take(1024).read_line(&mut line).map_err(|e| why(&e))?;
        let size = line.split(';').next().unwrap_or_default().trim();
        usize::from_str_radix(size, 16).map_err(|_| "the server's chunks can't be read".into())
    }
}

/// For reading a download as it arrives.
impl Read for Stream {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        Stream::read(self, buffer).map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Answers each connection in turn with the next text, and gives the address and the requests.
    fn server(answers: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let thread = std::thread::spawn(move || {
            answers
                .into_iter()
                .map(|answer| {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut request = String::new();
                    let mut lines = BufReader::new(socket.try_clone().unwrap());
                    while !request.ends_with("\r\n\r\n") {
                        lines.read_line(&mut request).unwrap();
                    }
                    socket.write_all(answer.as_bytes()).unwrap();
                    request
                })
                .collect()
        });
        (address, thread)
    }

    fn all(stream: &mut Stream) -> String {
        let (mut out, mut buffer) = (Vec::new(), [0; 7]);
        loop {
            match stream.read(&mut buffer).unwrap() {
                0 => return String::from_utf8(out).unwrap(),
                n => out.extend_from_slice(&buffer[..n]),
            }
        }
    }

    #[test]
    fn redirects_are_followed_and_chunks_joined() {
        let (address, requests) = server(vec![
            "HTTP/1.1 302 Found\r\nLocation: /real?token=1\r\n\r\n".into(),
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: video/mp2t\r\n\r\n\
             5\r\nhello\r\nA;x=1\r\n over there\r\n0\r\n\r\n"
                .replace("A;", "B;"),
        ]);
        let source = Source {
            user_agent: Some("Own/1\r\nX: y".into()),
            referrer: Some("http://ref".into()),
            ..Source::new(format!("{}/live/a b.ts", address.replace("://", "://us%20er:p:w@")))
        };
        let mut stream = open(&source, &Closer::default()).unwrap();
        assert_eq!(all(&mut stream), "hello over there");
        assert_eq!(stream.kind, "video/mp2t");
        let requests = requests.join().unwrap();
        assert!(requests[0].starts_with("GET /live/a%20b.ts HTTP/1.1\r\n"));
        assert!(requests[0].contains("\r\nUser-Agent: Own/1X: y\r\n"));
        assert!(requests[0].contains("\r\nReferer: http://ref\r\n"));
        assert!(requests[0].contains("\r\nAuthorization: Basic dXMgZXI6cDp3\r\n"), "{}", requests[0]);
        // Not passed on to wherever it redirects.
        assert!(!requests[1].contains("Authorization"));
        assert!(requests[1].starts_with("GET /real?token=1 HTTP/1.1\r\n"));
    }

    #[test]
    fn an_error_says_why_but_not_where() {
        let (address, _) = server(vec!["HTTP/1.1 403 Forbidden\r\n\r\n".into()]);
        assert_eq!(
            open(&Source::new(format!("{address}/user/pass/1.ts")), &Closer::default()).err().unwrap(),
            "the server answered 403"
        );
        let gone = open(&Source::new("http://nowhere.invalid/user/pass/1.ts"), &Closer::default()).err().unwrap();
        assert_eq!(gone, "the server's name wasn't found");
    }

    #[test]
    fn closing_from_another_thread_ends_a_read() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.write_all(b"HTTP/1.1 200 OK\r\n\r\nx").unwrap();
            socket // held open, sending nothing more
        });
        let closer = Closer::default();
        let source = Source::new(address);
        let mut stream = open(&source, &closer).unwrap();
        let mut buffer = [0; 8];
        assert_eq!(stream.read(&mut buffer), Ok(1));
        let started = Instant::now();
        let other = closer.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            other.close();
        });
        assert!(matches!(stream.read(&mut buffer), Ok(0) | Err(_)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(open(&source, &closer).is_err());
        drop(server.join());
    }

    #[test]
    fn a_download_cut_short_isnt_taken_for_all_of_it() {
        let answer = |length: usize| format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\nhello");
        let (address, _) = server(vec![answer(5), answer(9)]);
        let mut text = String::new();
        let mut get = || open(&Source::new(&address), &Closer::default()).unwrap().read_to_string(&mut text);
        assert_eq!(get().unwrap(), 5);
        assert!(get().is_err());
    }

    #[test]
    fn a_file_isnt_sent_again_until_it_changes() {
        let (address, requests) = server(vec![
            "HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nLast-Modified: Wed, 31 Jan 2024 20:00:00 GMT\r\n\r\none".into(),
            "HTTP/1.1 304 Not Modified\r\n\r\n".into(),
        ]);
        let (source, closer) = (Source::new(address), Closer::default());
        let mut first = open_file(&source, &closer, &Version::default()).unwrap().unwrap();
        assert_eq!(all(&mut first), "one");
        assert!(open_file(&source, &closer, &first.version).unwrap().is_none());
        let requests = requests.join().unwrap();
        assert!(requests[0].contains("\r\nAccept-Encoding: gzip\r\n") && !requests[0].contains("If-"));
        assert!(requests[1].contains("\r\nIf-None-Match: \"v1\"\r\n"));
        assert!(requests[1].contains("\r\nIf-Modified-Since: Wed, 31 Jan 2024 20:00:00 GMT\r\n"));
    }

    #[test]
    fn addresses_are_taken_apart() {
        let to = parse("https://tv.example:8443?a=1#x").unwrap();
        let is = Address { secure: true, host: "tv.example".into(), port: 8443, path: "/?a=1".into(), login: None };
        assert_eq!(to, is);
        assert_eq!(["a", "ab", "abc", "%61%zz"].map(base64), ["YQ==", "YWI=", "YWJj", "YSV6eg=="]);
        assert_eq!(parse("http://[::1]/x").unwrap().port, 80);
        let from = parse("http://a/one/two.ts?q=/z").unwrap();
        assert_eq!(follow(&from, "three.ts"), "http://a:80/one/three.ts");
        assert_eq!(follow(&from, "//b/c"), "http://b/c");
    }
}
