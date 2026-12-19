use std::io::{BufRead, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub const MAX_HEAD_BYTES: usize = 8 * 1024;
pub const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 64;

#[derive(Debug)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum HttpError {
    Closed,
    Malformed,
    HeadTooLarge,
    BodyTooLarge,
    Unsupported,
    /// The client took too long to send its request.
    TimedOut,
}

impl HttpError {
    pub fn status(&self) -> u16 {
        match self {
            HttpError::Closed | HttpError::Malformed => 400,
            HttpError::HeadTooLarge => 431,
            HttpError::BodyTooLarge => 413,
            HttpError::Unsupported => 501,
            HttpError::TimedOut => 408,
        }
    }
}

fn io_error(error: std::io::Error) -> HttpError {
    match error.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => HttpError::TimedOut,
        _ => HttpError::Malformed,
    }
}

/// A source whose next read can be bounded in time.
pub trait ReadTimeout {
    fn limit_read(&self, timeout: Duration) -> std::io::Result<()>;
}

impl ReadTimeout for &TcpStream {
    fn limit_read(&self, timeout: Duration) -> std::io::Result<()> {
        self.set_read_timeout(Some(timeout))
    }
}

/// Bounds the whole request, not only each read: a client sending a byte just
/// before every read timeout would otherwise hold its connection slot forever.
pub struct Deadline<R> {
    inner: R,
    deadline: Instant,
    per_read: Duration,
}

impl<R> Deadline<R> {
    pub fn new(inner: R, total: Duration, per_read: Duration) -> Self {
        Self {
            inner,
            deadline: Instant::now() + total,
            per_read,
        }
    }
}

impl<R: Read + ReadTimeout> Read for Deadline<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        self.inner.limit_read(left.min(self.per_read))?;
        self.inner.read(buf)
    }
}

pub fn read_request(reader: &mut impl BufRead) -> Result<Request, HttpError> {
    let mut head_bytes = 0;
    let request_line = read_line(reader, &mut head_bytes)?;
    if request_line.is_empty() {
        return Err(HttpError::Closed);
    }
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(HttpError::Malformed);
    };
    if !version.starts_with("HTTP/1.")
        || method.is_empty()
        || !method.bytes().all(|byte| byte.is_ascii_uppercase())
        || !target.starts_with('/')
    {
        return Err(HttpError::Malformed);
    }
    let path = target.split(['?', '#']).next().unwrap_or("/").to_string();

    let mut headers = Vec::new();
    loop {
        let line = read_line(reader, &mut head_bytes)?;
        if line.is_empty() {
            break;
        }
        if headers.len() >= MAX_HEADERS {
            return Err(HttpError::HeadTooLarge);
        }
        let (name, value) = line.split_once(':').ok_or(HttpError::Malformed)?;
        if name.is_empty() || name.contains(' ') {
            return Err(HttpError::Malformed);
        }
        headers.push((name.to_string(), value.trim().to_string()));
    }

    let mut request = Request {
        method: method.to_string(),
        path,
        headers,
        body: Vec::new(),
    };
    match request.header("transfer-encoding") {
        None => {}
        Some(value) if value.eq_ignore_ascii_case("chunked") => {
            if request.header("content-length").is_some() {
                return Err(HttpError::Malformed);
            }
            request.body = read_chunked(reader)?;
            return Ok(request);
        }
        Some(_) => return Err(HttpError::Unsupported),
    }
    let length = match request.header("content-length") {
        Some(value) => value.parse::<usize>().map_err(|_| HttpError::Malformed)?,
        None => 0,
    };
    if length > MAX_BODY_BYTES {
        return Err(HttpError::BodyTooLarge);
    }
    request.body = vec![0; length];
    reader.read_exact(&mut request.body).map_err(io_error)?;
    Ok(request)
}

fn read_chunked(reader: &mut impl BufRead) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    let mut line_bytes = 0;
    loop {
        let size_line = read_line(reader, &mut line_bytes)?;
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16).map_err(|_| HttpError::Malformed)?;
        if size > MAX_BODY_BYTES - body.len() {
            return Err(HttpError::BodyTooLarge);
        }
        if size == 0 {
            while !read_line(reader, &mut line_bytes)?.is_empty() {}
            return Ok(body);
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..]).map_err(io_error)?;
        if !read_line(reader, &mut line_bytes)?.is_empty() {
            return Err(HttpError::Malformed);
        }
    }
}

fn read_line(reader: &mut impl BufRead, head_bytes: &mut usize) -> Result<String, HttpError> {
    let remaining = MAX_HEAD_BYTES.saturating_sub(*head_bytes);
    let mut line = Vec::new();
    reader
        .by_ref()
        .take(remaining as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(io_error)?;
    *head_bytes += line.len();
    if *head_bytes > MAX_HEAD_BYTES {
        return Err(HttpError::HeadTooLarge);
    }
    if line.is_empty() {
        return Ok(String::new());
    }
    if line.pop() != Some(b'\n') {
        return Err(HttpError::Malformed);
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    String::from_utf8(line).map_err(|_| HttpError::Malformed)
}

pub fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Payload Too Large",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    }
}

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; \
img-src 'self' data:; font-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'";

pub const WOFF2: &str = "font/woff2";

/// Everything is fetched fresh except fonts, which never change under one name and are the only
/// sizeable files a phone fetches more than once.
fn cache_control(content_type: &str) -> &'static str {
    if content_type == WOFF2 {
        "private, max-age=604800, immutable"
    } else {
        "no-store"
    }
}

/// Who may show the page in a frame. Telegram Web runs a Mini App in an
/// iframe, so it may while Telegram sign-in is on; otherwise nobody may.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Framing {
    #[default]
    Deny,
    Telegram,
}

/// The framing headers for `framing`, each line ending in CRLF.
pub fn framing_headers(framing: Framing) -> &'static str {
    match framing {
        Framing::Deny => "Content-Security-Policy: CSP_PLACEHOLDER; frame-ancestors 'none'\r\nX-Frame-Options: DENY\r\n",
        Framing::Telegram => "Content-Security-Policy: CSP_PLACEHOLDER; frame-ancestors https://web.telegram.org\r\n",
    }
}

pub fn write_response(
    writer: &mut impl Write,
    status: u16,
    content_type: &str,
    body: &[u8],
    framing: Framing,
) -> std::io::Result<()> {
    let framing = framing_headers(framing).replace("CSP_PLACEHOLDER", CSP);
    let head = format!(
        "HTTP/1.1 {status} {}\r\n\
Content-Type: {content_type}\r\n\
Content-Length: {}\r\n\
Cache-Control: {}\r\n\
{framing}\
X-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\n\
Connection: close\r\n\r\n",
        reason(status),
        body.len(),
        cache_control(content_type),
    );
    writer.write_all(head.as_bytes())?;
    writer.write_all(body)?;
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(raw: &[u8]) -> Result<Request, HttpError> {
        read_request(&mut std::io::BufReader::new(raw))
    }

    #[test]
    fn parses_post_with_body_and_headers() {
        let request = parse(
            b"POST /api/rpc?x=1 HTTP/1.1\r\nHost: a\r\nX-Terax-Session: abc \r\nContent-Length: 2\r\n\r\n{}",
        )
        .expect("request");
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/rpc");
        assert_eq!(request.header("x-terax-session"), Some("abc"));
        assert_eq!(request.body, b"{}");
    }

    #[test]
    fn rejects_malformed_and_oversized_input() {
        assert_eq!(parse(b"").unwrap_err(), HttpError::Closed);
        assert_eq!(parse(b"GET\r\n\r\n").unwrap_err(), HttpError::Malformed);
        assert_eq!(
            parse(b"GET http://x/ HTTP/1.1\r\n\r\n").unwrap_err(),
            HttpError::Malformed
        );
        assert_eq!(
            parse(b"GET / HTTP/1.1\r\nBad Header: x\r\n\r\n").unwrap_err(),
            HttpError::Malformed
        );
        assert_eq!(
            parse(b"POST / HTTP/1.1\r\nTransfer-Encoding: gzip\r\n\r\n").unwrap_err(),
            HttpError::Unsupported
        );
        let big = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            MAX_BODY_BYTES + 1
        );
        assert_eq!(parse(big.as_bytes()).unwrap_err(), HttpError::BodyTooLarge);
        let long_header = format!(
            "GET / HTTP/1.1\r\nX: {}\r\n\r\n",
            "a".repeat(MAX_HEAD_BYTES)
        );
        assert_eq!(
            parse(long_header.as_bytes()).unwrap_err(),
            HttpError::HeadTooLarge
        );
        assert_eq!(
            parse(b"POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n{}").unwrap_err(),
            HttpError::Malformed
        );
    }

    /// Sends one byte per read, each just inside the read timeout.
    struct Trickle {
        data: Vec<u8>,
        sent: usize,
        delay: Duration,
        limits: std::cell::RefCell<Vec<Duration>>,
    }

    impl Read for Trickle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            std::thread::sleep(self.delay);
            let Some(byte) = self.data.get(self.sent) else {
                return Ok(0);
            };
            buf[0] = *byte;
            self.sent += 1;
            Ok(1)
        }
    }

    impl ReadTimeout for Trickle {
        fn limit_read(&self, timeout: Duration) -> std::io::Result<()> {
            self.limits.borrow_mut().push(timeout);
            Ok(())
        }
    }

    #[test]
    fn a_slow_client_runs_out_of_time_for_the_whole_request() {
        let mut raw = b"POST /api/rpc HTTP/1.1\r\nContent-Length: 64\r\n\r\n".to_vec();
        raw.extend_from_slice(&[b'x'; 64]);
        let trickle = Trickle {
            data: raw,
            sent: 0,
            delay: Duration::from_millis(2),
            limits: Default::default(),
        };
        let total = Duration::from_millis(60);
        let per_read = Duration::from_millis(40);
        let mut reader = std::io::BufReader::new(Deadline::new(trickle, total, per_read));
        let started = Instant::now();
        assert_eq!(read_request(&mut reader).unwrap_err(), HttpError::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));
        let deadline = reader.into_inner();
        assert!(deadline.inner.sent < deadline.inner.data.len());
        let limits = deadline.inner.limits.borrow();
        assert!(limits.iter().all(|limit| *limit <= per_read));
        assert!(limits.last().is_some_and(|limit| *limit < per_read));
    }

    #[test]
    fn a_prompt_client_is_read_whole() {
        let trickle = Trickle {
            data: b"GET / HTTP/1.1\r\n\r\n".to_vec(),
            sent: 0,
            delay: Duration::ZERO,
            limits: Default::default(),
        };
        let mut reader = std::io::BufReader::new(Deadline::new(
            trickle,
            Duration::from_secs(5),
            Duration::from_secs(1),
        ));
        assert_eq!(read_request(&mut reader).unwrap().path, "/");
    }

    #[test]
    fn decodes_chunked_bodies_within_limits() {
        let request = parse(
            b"POST /api/send HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n4;ext=1\r\n{\"a\"\r\n2\r\n:1\r\n1\r\n}\r\n0\r\n\r\n",
        )
        .expect("chunked request");
        assert_eq!(request.body, b"{\"a\":1}");
        let oversized = format!(
            "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n",
            MAX_BODY_BYTES + 1
        );
        assert_eq!(
            parse(oversized.as_bytes()).unwrap_err(),
            HttpError::BodyTooLarge
        );
        assert_eq!(
            parse(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 2\r\n\r\n")
                .unwrap_err(),
            HttpError::Malformed
        );
        assert_eq!(
            parse(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n0\r\n\r\n")
                .unwrap_err(),
            HttpError::Malformed
        );
    }

    fn head(framing: Framing) -> String {
        let mut out = Vec::new();
        write_response(&mut out, 200, "text/html", b"x", framing).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn framing_follows_telegram_sign_in() {
        let denied = head(Framing::Deny);
        assert!(denied.contains("frame-ancestors 'none'\r\n"));
        assert!(denied.contains("X-Frame-Options: DENY\r\n"));
        assert!(!denied.contains("telegram"));
        let telegram = head(Framing::Telegram);
        assert!(telegram.contains("frame-ancestors https://web.telegram.org\r\n"));
        assert!(!telegram.contains("X-Frame-Options"));
        assert!(!telegram.contains("'none'\r\n"));
        for head in [&denied, &telegram] {
            assert_eq!(head.matches("Content-Security-Policy:").count(), 1);
            assert!(head.contains("default-src 'none'; script-src 'self'"));
            assert!(head.contains("X-Content-Type-Options: nosniff\r\n"));
            assert!(head.ends_with("\r\n\r\nx"));
        }
        assert_eq!(Framing::default(), Framing::Deny);
    }

    #[test]
    fn only_fonts_are_cached_and_the_policy_allows_them() {
        let mut out = Vec::new();
        write_response(&mut out, 200, WOFF2, b"wOF2", Framing::Deny).unwrap();
        let font = String::from_utf8(out).unwrap();
        assert!(font.contains("Content-Type: font/woff2\r\n"));
        assert!(font.contains("Cache-Control: private, max-age=604800, immutable\r\n"));
        assert!(font.contains("font-src 'self'"));
        let page = head(Framing::Deny);
        assert!(page.contains("Cache-Control: no-store\r\n"));
    }
}
