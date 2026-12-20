//! HTTP/1.1 on the wire for the Data Plane: read one request head, write one
//! response. `httparse` does the parsing; this module decides what the plane
//! accepts and formats what it sends.
//!
//! The plane serves `GET` and `HEAD` without request bodies. A request that
//! announces a body is refused and its connection closed, so this server and a
//! proxy in front of it can never disagree about where a request ends.

use std::cell::RefCell;
use std::io::{self, IoSlice, Write};
use std::mem::MaybeUninit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::TcpStream;

/// Largest request head accepted.
pub(super) const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Sent on every response. Delivered bytes are untrusted, and query values are
/// reflected into them, so no browser may sniff, run or embed them, or leak
/// the capability URL as a referrer.
const SECURITY_HEADERS: &[u8] = b"x-content-type-options: nosniff\r\n\
referrer-policy: no-referrer\r\n\
content-security-policy: default-src 'none'; sandbox\r\n";

pub(super) struct Request<'b> {
    pub head_only: bool,
    /// Origin-form target: path and optional query.
    pub target: &'b str,
    pub if_none_match: Option<&'b [u8]>,
    pub keep_alive: bool,
}

pub(super) enum Parsed<'b> {
    /// A request and the number of bytes its head occupies.
    Complete(Request<'b>, usize),
    Partial,
    Refused(Status),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Status {
    Ok,
    NotModified,
    BadRequest,
    NotFound,
    MethodNotAllowed,
    HeadersTooLarge,
    Internal,
}

impl Status {
    fn line(self) -> &'static [u8] {
        match self {
            Status::Ok => b"HTTP/1.1 200 OK\r\n",
            Status::NotModified => b"HTTP/1.1 304 Not Modified\r\n",
            Status::BadRequest => b"HTTP/1.1 400 Bad Request\r\n",
            Status::NotFound => b"HTTP/1.1 404 Not Found\r\n",
            Status::MethodNotAllowed => b"HTTP/1.1 405 Method Not Allowed\r\nallow: GET, HEAD\r\n",
            Status::HeadersTooLarge => b"HTTP/1.1 431 Request Header Fields Too Large\r\n",
            Status::Internal => b"HTTP/1.1 500 Internal Server Error\r\n",
        }
    }
}

pub(super) fn parse(buf: &[u8]) -> Parsed<'_> {
    let mut headers = [MaybeUninit::<httparse::Header<'_>>::uninit(); MAX_HEADERS];
    let mut request = httparse::Request::new(&mut []);
    let len = match request.parse_with_uninit_headers(buf, &mut headers) {
        Ok(httparse::Status::Complete(len)) => len,
        Ok(httparse::Status::Partial) => return Parsed::Partial,
        Err(httparse::Error::TooManyHeaders) => return Parsed::Refused(Status::HeadersTooLarge),
        Err(_) => return Parsed::Refused(Status::BadRequest),
    };
    let head_only = match request.method {
        Some("GET") => false,
        Some("HEAD") => true,
        _ => return Parsed::Refused(Status::MethodNotAllowed),
    };
    let (Some(target), Some(version)) = (request.path, request.version) else {
        return Parsed::Refused(Status::BadRequest);
    };

    let mut if_none_match = None;
    let mut keep_alive = version == 1;
    for header in request.headers.iter() {
        let name = header.name;
        if name.eq_ignore_ascii_case("if-none-match") {
            if_none_match.get_or_insert(header.value);
        } else if name.eq_ignore_ascii_case("connection") {
            for token in header.value.split(|&b| b == b',') {
                let token = token.trim_ascii();
                if token.eq_ignore_ascii_case(b"close") {
                    keep_alive = false;
                } else if version == 0 && token.eq_ignore_ascii_case(b"keep-alive") {
                    keep_alive = true;
                }
            }
        } else if name.eq_ignore_ascii_case("transfer-encoding")
            || (name.eq_ignore_ascii_case("content-length") && header.value.trim_ascii() != b"0")
        {
            return Parsed::Refused(Status::BadRequest);
        }
    }

    Parsed::Complete(
        Request {
            head_only,
            target,
            if_none_match,
            keep_alive,
        },
        len,
    )
}

/// Header fields of one response, apart from those every response carries.
#[derive(Default)]
pub(super) struct Fields<'a> {
    pub content_type: Option<&'a [u8]>,
    pub cache_control: Option<&'static str>,
    pub etag: Option<&'a [u8]>,
    /// `None` omits the field, as a `304` does.
    pub content_length: Option<usize>,
    pub close: bool,
}

/// Format a response head into `out`, replacing its contents.
pub(super) fn head(out: &mut Vec<u8>, status: Status, fields: &Fields<'_>) {
    out.clear();
    out.extend_from_slice(status.line());
    push_date(out);
    if let Some(value) = fields.content_type {
        field(out, b"content-type: ", value);
    }
    if let Some(value) = fields.cache_control {
        field(out, b"cache-control: ", value.as_bytes());
    }
    if let Some(value) = fields.etag {
        field(out, b"etag: ", value);
    }
    if let Some(length) = fields.content_length {
        let _ = write!(out, "content-length: {length}\r\n");
    }
    out.extend_from_slice(SECURITY_HEADERS);
    if fields.close {
        out.extend_from_slice(b"connection: close\r\n");
    }
    out.extend_from_slice(b"\r\n");
}

fn field(out: &mut Vec<u8>, name: &[u8], value: &[u8]) {
    out.extend_from_slice(name);
    out.extend_from_slice(value);
    out.extend_from_slice(b"\r\n");
}

/// Append the `date` field, formatting at most once a second per thread.
fn push_date(out: &mut Vec<u8>) {
    thread_local! {
        static CACHED: RefCell<(u64, String)> = const { RefCell::new((u64::MAX, String::new())) };
    }
    let now = SystemTime::now();
    let second = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    CACHED.with_borrow_mut(|(cached_second, text)| {
        if *cached_second != second {
            *cached_second = second;
            *text = httpdate::fmt_http_date(now);
        }
        field(out, b"date: ", text.as_bytes());
    });
}

/// Write every slice, in order. Tries the socket first and waits only when
/// its buffer is full, so the common case is one `writev` and no timer.
pub(super) async fn write_all(
    stream: &TcpStream,
    mut slices: &mut [IoSlice<'_>],
) -> io::Result<()> {
    while !slices.is_empty() {
        match stream.try_write_vectored(slices) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => IoSlice::advance_slices(&mut slices, written),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                tokio::time::timeout(WRITE_TIMEOUT, stream.writable())
                    .await
                    .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete(raw: &str) -> Request<'_> {
        match parse(raw.as_bytes()) {
            Parsed::Complete(request, len) => {
                assert_eq!(len, raw.len());
                request
            }
            Parsed::Partial => panic!("partial: {raw:?}"),
            Parsed::Refused(status) => panic!("refused {status:?}: {raw:?}"),
        }
    }

    fn refused(raw: &str) -> Status {
        match parse(raw.as_bytes()) {
            Parsed::Refused(status) => status,
            _ => panic!("accepted: {raw:?}"),
        }
    }

    #[test]
    fn reads_target_validator_and_method() {
        let request = complete("GET /abc?x=1 HTTP/1.1\r\nHost: h\r\nIF-None-Match: \"t\"\r\n\r\n");
        assert_eq!(request.target, "/abc?x=1");
        assert_eq!(request.if_none_match, Some(&b"\"t\""[..]));
        assert!(!request.head_only && request.keep_alive);
        assert!(complete("HEAD / HTTP/1.1\r\n\r\n").head_only);
    }

    #[test]
    fn keep_alive_follows_version_and_connection_tokens() {
        assert!(!complete("GET / HTTP/1.1\r\nConnection: keep-alive, Close\r\n\r\n").keep_alive);
        assert!(!complete("GET / HTTP/1.0\r\n\r\n").keep_alive);
        assert!(complete("GET / HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n").keep_alive);
    }

    #[test]
    fn waits_for_the_whole_head() {
        assert!(matches!(parse(b""), Parsed::Partial));
        assert!(matches!(
            parse(b"GET / HTTP/1.1\r\nHost: h\r\n"),
            Parsed::Partial
        ));
    }

    #[test]
    fn stops_at_the_end_of_the_first_request() {
        let raw = b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\n\r\n";
        let Parsed::Complete(request, len) = parse(raw) else {
            panic!("not complete")
        };
        assert_eq!((request.target, len), ("/a", 19));
    }

    #[test]
    fn refuses_other_methods_and_any_request_body() {
        assert_eq!(refused("POST / HTTP/1.1\r\n\r\n"), Status::MethodNotAllowed);
        assert_eq!(
            refused("GET / HTTP/1.1\r\nContent-Length: 5\r\n\r\n"),
            Status::BadRequest
        );
        assert_eq!(
            refused("GET / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"),
            Status::BadRequest
        );
        assert_eq!(refused("PRI * HTTP/2.0\r\n\r\n"), Status::BadRequest);
        assert_eq!(refused("GET /\r\n\r\n"), Status::BadRequest);
        assert!(!complete("GET / HTTP/1.1\r\nContent-Length: 0\r\n\r\n").head_only);
    }

    #[test]
    fn refuses_more_headers_than_it_stores() {
        let mut raw = String::from("GET / HTTP/1.1\r\n");
        for i in 0..=MAX_HEADERS {
            raw.push_str(&format!("x-{i}: 1\r\n"));
        }
        raw.push_str("\r\n");
        assert_eq!(refused(&raw), Status::HeadersTooLarge);
    }

    #[test]
    fn head_carries_security_headers_and_only_the_given_fields() {
        let mut out = Vec::new();
        head(
            &mut out,
            Status::NotFound,
            &Fields {
                content_length: Some(0),
                close: true,
                ..Fields::default()
            },
        );
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("HTTP/1.1 404 Not Found\r\ndate: "));
        assert!(text.contains("\r\ncontent-length: 0\r\n"));
        assert!(text.contains("\r\ncontent-security-policy: default-src 'none'; sandbox\r\n"));
        assert!(text.ends_with("connection: close\r\n\r\n"));
        assert!(!text.contains("\r\netag:") && !text.contains("\r\ncontent-type:"));
    }
}
