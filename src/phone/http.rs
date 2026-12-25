//! The little of HTTP/1.1 the phone's page needs, spoken to the proxy in front of it on
//! this machine (Tailscale's): one request at a time, its head read by `httparse`, its
//! body by `Content-Length` and nothing else, and every answer with the headers that
//! keep a browser from running, framing or keeping what it shouldn't.

use serde_json::Value;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The longest request head read: its line and its headers.
const HEAD_MAX: usize = 16 * 1024;
const HEADERS_MAX: usize = 64;
/// The longest body read: what someone types or pastes on a phone.
pub const BODY_MAX: usize = 256 * 1024;
/// How long one write may take: a phone that went out of reach doesn't hold a stream.
const WRITE_WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, PartialEq)]
pub struct Request {
    pub method: String,
    /// The path as sent: nothing Odnu serves needs decoding.
    pub path: String,
    query: Vec<(String, String)>,
    /// Names in lower case.
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        let found = self.headers.iter().find(|(n, _)| n == name);
        found.map(|(_, v)| v.as_str())
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        let found = self.query.iter().find(|(n, _)| n == name);
        found.map(|(_, v)| v.as_str())
    }

    /// A cookie's value. A proxy may split the header, so every `Cookie` line counts.
    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .filter(|(n, _)| n == "cookie")
            .flat_map(|(_, v)| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v)
    }
}

/// Why a request isn't answered as asked: the status, and the words for it.
#[derive(Debug, PartialEq)]
pub struct Refused(pub u16, pub &'static str);

/// Reads requests off one connection.
pub struct Reader<R> {
    io: R,
    buf: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub fn new(io: R) -> Reader<R> {
        Reader {
            io,
            buf: Vec::new(),
        }
    }

    /// The next request; none once the other side has closed.
    pub async fn next(&mut self) -> Result<Option<Request>, Refused> {
        let (mut request, head, length) = loop {
            if let Some(read) = parse(&self.buf)? {
                break read;
            }
            if self.buf.len() > HEAD_MAX {
                return Err(Refused(431, "the request's headers are too long"));
            }
            if !self.more().await {
                return match self.buf.is_empty() {
                    true => Ok(None),
                    false => Err(Refused(400, "the request was cut short")),
                };
            }
        };
        if head > HEAD_MAX {
            return Err(Refused(431, "the request's headers are too long"));
        }
        if length > BODY_MAX {
            return Err(Refused(413, "that is too long to send at once"));
        }
        while self.buf.len() < head + length {
            if !self.more().await {
                return Err(Refused(400, "the request was cut short"));
            }
        }
        request.body = self.buf[head..head + length].to_vec();
        self.buf.drain(..head + length);
        Ok(Some(request))
    }

    async fn more(&mut self) -> bool {
        let mut chunk = [0u8; 8192];
        match self.io.read(&mut chunk).await {
            Ok(0) | Err(_) => false,
            Ok(n) => {
                self.buf.extend_from_slice(&chunk[..n]);
                true
            }
        }
    }

    /// Returns once the other side has closed. For a connection that only listens now.
    pub async fn closed(&mut self) {
        while self.more().await {
            self.buf.clear();
        }
    }
}

/// A request's head, once it is all there: the request without its body, how long the
/// head was, and how long the body will be.
fn parse(buf: &[u8]) -> Result<Option<(Request, usize, usize)>, Refused> {
    const MALFORMED: Refused = Refused(400, "that isn't a request Odnu can read");
    let mut headers = [httparse::EMPTY_HEADER; HEADERS_MAX];
    let mut head = httparse::Request::new(&mut headers);
    let end = match head.parse(buf) {
        Ok(httparse::Status::Complete(end)) => end,
        Ok(httparse::Status::Partial) => return Ok(None),
        Err(httparse::Error::TooManyHeaders) => {
            return Err(Refused(431, "the request has too many headers"));
        }
        Err(_) => return Err(MALFORMED),
    };
    let (method, target) = (head.method.unwrap_or(""), head.path.unwrap_or(""));
    if head.version != Some(1) {
        return Err(Refused(505, "Odnu's page speaks HTTP/1.1"));
    }
    if !matches!(method, "GET" | "POST") {
        return Err(Refused(405, "Odnu's page takes GET and POST"));
    }
    if !target.starts_with('/') {
        return Err(MALFORMED);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut kept = Vec::new();
    for h in head.headers.iter() {
        let value = std::str::from_utf8(h.value).map_err(|_| MALFORMED)?;
        kept.push((h.name.to_ascii_lowercase(), value.trim().to_string()));
    }
    // Two of one of these is two readings of one request: refused, not chosen between.
    for once in ["host", "content-length", "origin"] {
        if kept.iter().filter(|(n, _)| n == once).count() > 1 {
            return Err(MALFORMED);
        }
    }
    if kept.iter().any(|(n, _)| n == "transfer-encoding") {
        return Err(Refused(501, "the request's body needs a Content-Length"));
    }
    let length = match kept.iter().find(|(n, _)| n == "content-length") {
        None => 0,
        Some((_, v)) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => {
            v.parse().unwrap_or(usize::MAX)
        }
        Some(_) => return Err(MALFORMED),
    };
    let request = Request {
        method: method.into(),
        path: path.into(),
        query: query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .map(|(n, v)| (decoded(n), decoded(v)))
            .collect(),
        headers: kept,
        body: Vec::new(),
    };
    Ok(Some((request, end, length)))
}

/// `%41` and `+` as a browser's query writes them.
fn decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |at: usize| b.get(at).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                i += 2;
            }
            (b'+', ..) => out.push(b' '),
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What goes back, whole.
#[derive(Debug)]
pub struct Response {
    pub status: u16,
    kind: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, kind: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status,
            kind,
            headers: Vec::new(),
            body: body.into(),
        }
    }

    pub fn json(status: u16, body: &Value) -> Response {
        Response::new(status, "application/json", body.to_string())
            .with("Cache-Control", "no-store".into())
    }

    /// An answer that isn't what was asked for, and why, as the page shows it.
    pub fn refused(why: &Refused) -> Response {
        Response::json(why.0, &serde_json::json!({ "refused": why.1 }))
    }

    pub fn with(mut self, name: &'static str, value: String) -> Response {
        self.headers.push((name, value));
        self
    }
}

/// On every answer. The page runs only its own files, loads nothing from anywhere else,
/// can't be put in another site's frame, and tells no other site where it was.
const GUARDS: &str = "Content-Security-Policy: default-src 'none'; script-src 'self'; \
style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; manifest-src 'self'; \
worker-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
X-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\n\
Cross-Origin-Opener-Policy: same-origin\r\n\
Cross-Origin-Resource-Policy: same-origin\r\n";

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        505 => "HTTP Version Not Supported",
        _ => "Error",
    }
}

async fn put(w: &mut (impl AsyncWrite + Unpin), bytes: &[u8]) -> std::io::Result<()> {
    let write = async {
        w.write_all(bytes).await?;
        w.flush().await
    };
    match tokio::time::timeout(WRITE_WITHIN, write).await {
        Ok(done) => done,
        Err(_) => Err(std::io::ErrorKind::TimedOut.into()),
    }
}

/// Send `response`; with `keep`, the connection stays for the next request.
pub async fn send(
    w: &mut (impl AsyncWrite + Unpin),
    response: &Response,
    keep: bool,
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n{GUARDS}",
        response.status,
        reason(response.status)
    );
    if response.status != 304 {
        head += &format!(
            "Content-Type: {}\r\nContent-Length: {}\r\n",
            response.kind,
            response.body.len()
        );
    }
    for (name, value) in &response.headers {
        head += &format!("{name}: {value}\r\n");
    }
    if !keep {
        head += "Connection: close\r\n";
    }
    head += "\r\n";
    let mut out = head.into_bytes();
    if response.status != 304 {
        out.extend_from_slice(&response.body);
    }
    put(w, &out).await
}

/// Start a stream of events (`text/event-stream`), which ends with the connection.
pub async fn open_stream(
    w: &mut (impl AsyncWrite + Unpin),
    headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 200 OK\r\n{GUARDS}Content-Type: text/event-stream\r\n\
         Cache-Control: no-store\r\nConnection: close\r\n"
    );
    for (name, value) in headers {
        head += &format!("{name}: {value}\r\n");
    }
    put(w, format!("{head}\r\n").as_bytes()).await
}

/// One event: a JSON object, which has no line break of its own.
pub async fn say(w: &mut (impl AsyncWrite + Unpin), event: &Value) -> std::io::Result<()> {
    put(w, format!("data: {event}\n\n").as_bytes()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn read(bytes: &[u8]) -> Result<Option<Request>, Refused> {
        Reader::new(bytes).next().await
    }

    #[tokio::test]
    async fn requests_come_off_one_connection_one_after_the_other() {
        let two = b"POST /rpc?id=t3&name=a%20b+c HTTP/1.1\r\nHost: x.ts.net\r\n\
                    Cookie: a=1; odnu=k\r\nContent-Length: 5\r\n\r\nhelloGET / HTTP/1.1\r\nHOST: x\r\n\r\n";
        let mut r = Reader::new(&two[..]);
        let one = r.next().await.unwrap().unwrap();
        assert_eq!((one.method.as_str(), one.path.as_str()), ("POST", "/rpc"));
        assert_eq!(one.param("id"), Some("t3"));
        assert_eq!(one.param("name"), Some("a b c"));
        assert_eq!(one.header("host"), Some("x.ts.net"));
        assert_eq!(one.cookie("odnu"), Some("k"));
        assert_eq!(one.cookie("dnu"), None);
        assert_eq!(one.body, b"hello");
        let two = r.next().await.unwrap().unwrap();
        assert_eq!((two.path.as_str(), two.body.len()), ("/", 0));
        assert_eq!(two.header("host"), Some("x"), "whatever its case");
        assert_eq!(r.next().await, Ok(None), "the other side closed");
    }

    #[tokio::test]
    async fn anything_that_reads_two_ways_is_refused() {
        let status = |bytes: &'static str| async move {
            match read(bytes.as_bytes()).await {
                Err(Refused(status, _)) => status,
                other => panic!("{bytes:?} was read as {other:?}"),
            }
        };
        assert_eq!(
            status("GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n").await,
            400
        );
        for length in ["-1", "+5", "5, 5", "0x5", ""] {
            let text = format!("POST /rpc HTTP/1.1\r\nContent-Length: {length}\r\n\r\nhello");
            assert_eq!(
                status(Box::leak(text.into_boxed_str())).await,
                400,
                "{length:?}"
            );
        }
        assert_eq!(
            status("POST / HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello!").await,
            400
        );
        assert_eq!(
            status("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n").await,
            501
        );
        assert_eq!(status("GET http://evil/ HTTP/1.1\r\n\r\n").await, 400);
        assert_eq!(status("GET / HTTP/1.0\r\n\r\n").await, 505);
        assert_eq!(status("DELETE / HTTP/1.1\r\n\r\n").await, 405);
        assert_eq!(status("GET / HTTP/1.1\r\nHost: a").await, 400, "cut short");
        assert_eq!(status("\x16\x03\x01\x02\x00\x01\x00\x01").await, 400, "TLS");
    }

    #[tokio::test]
    async fn what_is_too_long_is_refused_before_it_is_kept() {
        let long = format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(HEAD_MAX));
        assert_eq!(read(long.as_bytes()).await.err().map(|r| r.0), Some(431));
        let many = format!(
            "GET / HTTP/1.1\r\n{}\r\n",
            "X: y\r\n".repeat(HEADERS_MAX + 1)
        );
        assert_eq!(read(many.as_bytes()).await.err().map(|r| r.0), Some(431));
        let big = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            BODY_MAX + 1
        );
        assert_eq!(read(big.as_bytes()).await.err().map(|r| r.0), Some(413));
        let huge = "POST / HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\n";
        assert_eq!(read(huge.as_bytes()).await.err().map(|r| r.0), Some(413));
    }

    #[test]
    fn a_query_is_decoded_and_a_broken_escape_stays_as_it_is() {
        assert_eq!(decoded("a%2Fb+c%C3%A9"), "a/b cé");
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%4"), "%4");
        assert_eq!(decoded("%zz%é"), "%zz%é");
    }

    #[tokio::test]
    async fn every_answer_carries_the_guards() {
        let mut out = Vec::new();
        let r = Response::json(200, &serde_json::json!({"a": 1})).with("ETag", "\"1\"".into());
        send(&mut out, &r, true).await.unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"), "{text}");
        for part in [
            "script-src 'self'",
            "frame-ancestors 'none'",
            "nosniff",
            "Cache-Control: no-store\r\n",
            "Content-Length: 7\r\n",
            "ETag: \"1\"\r\n",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert!(!text.contains("Connection: close"));
        assert!(text.ends_with("\r\n\r\n{\"a\":1}"), "{text}");
        let mut stream = Vec::new();
        open_stream(&mut stream, &[("Set-Cookie", "a=1")])
            .await
            .unwrap();
        say(&mut stream, &serde_json::json!({"a": "x\ny"}))
            .await
            .unwrap();
        let text = String::from_utf8(stream).unwrap();
        assert!(text.contains("frame-ancestors 'none'"), "{text}");
        assert!(
            text.ends_with("\r\n\r\ndata: {\"a\":\"x\\ny\"}\n\n"),
            "{text}"
        );
    }
}
