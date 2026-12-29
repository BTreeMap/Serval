//! HTTP/1.1 subset: `GET`, `HEAD`, no request body. Announced body is refused and connection closed,
//! so no proxy in front can disagree about where request ends.

use std::cell::Cell;
use std::io::{self, IoSlice};
use std::mem::MaybeUninit;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::net::TcpStream;

use crate::crypto::{ETAG_HEADER_LEN, ID_LEN};
use crate::db::models::CacheMode;

pub(super) const MAX_HEAD: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// Body is untrusted and has query values in it: browser must not sniff, run or embed it,
/// or leak its address as referrer.
const SECURITY_HEADERS: &[u8] = b"x-content-type-options: nosniff\r\n\
referrer-policy: no-referrer\r\n\
content-security-policy: default-src 'none'; sandbox\r\n";

pub(super) struct Request<'b> {
    pub head_only: bool,
    pub target: &'b str,
    pub if_none_match: Option<&'b [u8]>,
    pub keep_alive: bool,
}

pub(super) enum Parsed<'b> {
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
    /// Fixed lengths: copied in place, no `memcpy` call.
    fn write(self, out: &mut Vec<u8>) {
        match self {
            Status::Ok => out.extend_from_slice(b"HTTP/1.1 200 OK\r\n"),
            Status::NotModified => out.extend_from_slice(b"HTTP/1.1 304 Not Modified\r\n"),
            Status::BadRequest => out.extend_from_slice(b"HTTP/1.1 400 Bad Request\r\n"),
            Status::NotFound => out.extend_from_slice(b"HTTP/1.1 404 Not Found\r\n"),
            Status::MethodNotAllowed => {
                out.extend_from_slice(b"HTTP/1.1 405 Method Not Allowed\r\nallow: GET, HEAD\r\n");
            }
            Status::HeadersTooLarge => {
                out.extend_from_slice(b"HTTP/1.1 431 Request Header Fields Too Large\r\n");
            }
            Status::Internal => out.extend_from_slice(b"HTTP/1.1 500 Internal Server Error\r\n"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Tag<'a> {
    Id(&'a [u8; ID_LEN]),
    Hash(&'a [u8; ETAG_HEADER_LEN]),
}

impl Tag<'_> {
    /// Whether `If-None-Match` names it. Proxy that compresses makes tag a weak one, and client may hold several versions.
    pub(super) fn matches(self, value: &[u8]) -> bool {
        // One tag as this server gave it: usual case, so no loop.
        self.is(value.trim_ascii())
            || value.len() > self.len()
                && value.split(|&b| b == b',').any(|tag| {
                    let tag = tag.trim_ascii();
                    self.is(tag.strip_prefix(b"W/").unwrap_or(tag))
                })
    }

    fn len(self) -> usize {
        match self {
            Tag::Id(_) => ID_LEN + 2,
            Tag::Hash(_) => ETAG_HEADER_LEN,
        }
    }

    fn is(self, tag: &[u8]) -> bool {
        match self {
            Tag::Id(id) => {
                tag.len() == ID_LEN + 2
                    && tag[0] == b'"'
                    && tag[ID_LEN + 1] == b'"'
                    && <&[u8; ID_LEN]>::try_from(&tag[1..=ID_LEN]).is_ok_and(|inner| inner == id)
            }
            Tag::Hash(hash) => {
                <&[u8; ETAG_HEADER_LEN]>::try_from(tag).is_ok_and(|given| given == hash)
            }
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

#[derive(Default)]
pub(super) struct Fields<'a> {
    pub content_type: Option<&'a [u8]>,
    pub cache: Option<CacheMode>,
    pub etag: Option<Tag<'a>>,
    /// None: field is left out, as in `304`.
    pub content_length: Option<usize>,
    pub close: bool,
}

/// Fixed text is copied in place. Only content type calls `memcpy`, slow in musl for short runs.
pub(super) fn head(out: &mut Vec<u8>, status: Status, fields: &Fields<'_>) {
    out.clear();
    status.write(out);
    out.extend_from_slice(&date_line());
    if let Some(value) = fields.content_type {
        out.extend_from_slice(b"content-type: ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    match fields.cache {
        Some(CacheMode::Immutable) => {
            out.extend_from_slice(b"cache-control: public, max-age=31536000, immutable\r\n");
        }
        Some(CacheMode::Mutable) => out.extend_from_slice(b"cache-control: no-cache\r\n"),
        None => {}
    }
    match fields.etag {
        Some(Tag::Id(id)) => {
            out.extend_from_slice(b"etag: \"");
            out.extend_from_slice(id);
            out.extend_from_slice(b"\"\r\n");
        }
        Some(Tag::Hash(hash)) => {
            out.extend_from_slice(b"etag: ");
            out.extend_from_slice(hash);
            out.extend_from_slice(b"\r\n");
        }
        None => {}
    }
    if let Some(mut length) = fields.content_length {
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (length % 10) as u8;
            length /= 10;
            if length == 0 {
                break;
            }
        }
        out.extend_from_slice(b"content-length: ");
        for &digit in &digits[at..] {
            out.push(digit);
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(SECURITY_HEADERS);
    if fields.close {
        out.extend_from_slice(b"connection: close\r\n");
    }
    out.extend_from_slice(b"\r\n");
}

const DATE_LINE: usize = "date: Sun, 06 Nov 1994 08:49:37 GMT\r\n".len();

/// At most once a second per thread.
fn date_line() -> [u8; DATE_LINE] {
    thread_local! {
        static CACHED: Cell<(u64, [u8; DATE_LINE])> = const { Cell::new((u64::MAX, [0; DATE_LINE])) };
    }
    let now = SystemTime::now();
    let second = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (cached_second, line) = CACHED.get();
    if cached_second == second {
        return line;
    }
    let mut line = [0; DATE_LINE];
    line[..6].copy_from_slice(b"date: ");
    line[6..DATE_LINE - 2].copy_from_slice(httpdate::fmt_http_date(now).as_bytes());
    line[DATE_LINE - 2..].copy_from_slice(b"\r\n");
    CACHED.set((second, line));
    line
}

/// Socket first, wait only when its buffer is full: no timer in common case.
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
    fn a_tag_is_found_weak_strong_and_among_others() {
        let id = [b'a'; ID_LEN];
        let mut hash = [b'h'; ETAG_HEADER_LEN];
        (hash[0], hash[ETAG_HEADER_LEN - 1]) = (b'"', b'"');
        let quoted = format!("\"{}\"", "a".repeat(ID_LEN));
        for (tag, mine) in [
            (Tag::Id(&id), quoted.as_str()),
            (Tag::Hash(&hash), std::str::from_utf8(&hash).unwrap()),
        ] {
            for value in [
                mine.to_owned(),
                format!(" {mine}\t"),
                format!("W/{mine}"),
                format!("\"x\", {mine}"),
                format!("W/\"x\",W/{mine} ,\"y\""),
            ] {
                assert!(tag.matches(value.as_bytes()), "{value}");
            }
            let bare = mine.trim_matches('"');
            for value in [
                "",
                "*",
                "\"x\"",
                bare,
                &format!("w/{mine}"),
                &format!("\"x{mine}"),
            ] {
                assert!(!tag.matches(value.as_bytes()), "{value}");
            }
        }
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
