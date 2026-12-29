use std::convert::Infallible;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use super::*;
use crate::cache::DeliveryCache;
use crate::crypto::IdSigner;
use crate::db::Repository;
use crate::db::models::DeliveryRecord;

struct Plane {
    addr: SocketAddr,
    state: DeliveryState,
    stop: Option<oneshot::Sender<()>>,
    served: tokio::task::JoinHandle<()>,
}

impl Plane {
    async fn start() -> Self {
        // Nothing listens there: miss fails fast.
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(Duration::from_millis(200))
            .connect_lazy("postgres://u:p@127.0.0.1:1/d")
            .unwrap();
        let state = DeliveryState {
            repo: Repository::new(pool),
            cache: DeliveryCache::new(256 << 20),
            signer: IdSigner::new("delivery-test-secret-delivery-test-secret"),
            loader: tokio::runtime::Handle::current(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let served = tokio::spawn(serve(listener, state.clone(), async {
            let _ = stopped.await;
        }));
        Self {
            addr,
            state,
            stop: Some(stop),
            served,
        }
    }

    async fn route(&self, content: &str, content_type: &str) -> String {
        let id = self.state.signer.random_id();
        let hash = self.state.signer.content_id(content);
        self.put(&id, content, content_type, CacheMode::Mutable, hash)
            .await;
        id
    }

    async fn version(&self, content: &str) -> String {
        let id = self.state.signer.content_id(content);
        self.put(
            &id,
            content,
            "text/plain; charset=utf-8",
            CacheMode::Immutable,
            id.clone(),
        )
        .await;
        id
    }

    async fn put(
        &self,
        id: &str,
        content: &str,
        content_type: &str,
        mode: CacheMode,
        hash: String,
    ) {
        let record = DeliveryRecord {
            content: content.to_owned(),
            content_type: content_type.to_owned(),
            cache_mode: mode,
            target_hash: hash,
        };
        self.state
            .cache
            .get_or_load(&RouteId::parse(id).unwrap(), || async {
                Ok::<_, Infallible>(CachedSnippet::new(record.clone(), &self.state.signer))
            })
            .await
            .unwrap();
    }

    async fn connect(&self) -> Client {
        Client {
            stream: TcpStream::connect(self.addr).await.unwrap(),
            pending: Vec::new(),
        }
    }
}

struct Client {
    stream: TcpStream,
    pending: Vec<u8>,
}

struct Response {
    status: u16,
    head: String,
    body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.head
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
    }
}

impl Client {
    async fn send(&mut self, raw: &str) {
        self.stream.write_all(raw.as_bytes()).await.unwrap();
    }

    async fn fill(&mut self) -> usize {
        let mut chunk = [0u8; 8192];
        let read = tokio::time::timeout(Duration::from_secs(5), self.stream.read(&mut chunk))
            .await
            .expect("server went quiet")
            .unwrap_or(0);
        self.pending.extend_from_slice(&chunk[..read]);
        read
    }

    async fn read(&mut self, bodiless: bool) -> Response {
        let head_end = loop {
            if let Some(at) = self.pending.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            assert!(self.fill().await > 0, "closed before a full response head");
        };
        let head = String::from_utf8(self.pending[..head_end].to_vec()).unwrap();
        let status: u16 = head[9..12].parse().unwrap();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .map_or(0, |value| value.parse::<usize>().unwrap());
        let length = if bodiless || status == 304 { 0 } else { length };
        while self.pending.len() < head_end + length {
            assert!(self.fill().await > 0, "closed inside a body");
        }
        let body = String::from_utf8(self.pending[head_end..head_end + length].to_vec()).unwrap();
        self.pending.drain(..head_end + length);
        Response { status, head, body }
    }

    async fn get(&mut self, target: &str) -> Response {
        self.send(&format!("GET {target} HTTP/1.1\r\nHost: t\r\n\r\n"))
            .await;
        self.read(false).await
    }

    async fn closed(&mut self) -> bool {
        self.pending.is_empty() && self.fill().await == 0
    }
}

const SECURITY: [(&str, &str); 3] = [
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("content-security-policy", "default-src 'none'; sandbox"),
];

fn assert_hardened(response: &Response) {
    for (name, value) in SECURITY {
        assert_eq!(
            response.header(name),
            Some(value),
            "{name} in {:?}",
            response.head
        );
    }
    assert!(response.header("date").is_some());
}

#[tokio::test]
async fn serves_a_route_with_its_stored_type_and_a_strong_validator() {
    let plane = Plane::start().await;
    let id = plane.route("hello", "text/markdown").await;
    let mut client = plane.connect().await;

    let response = client.get(&format!("/{id}")).await;
    assert_eq!((response.status, response.body.as_str()), (200, "hello"));
    assert_eq!(response.header("content-type"), Some("text/markdown"));
    assert_eq!(response.header("cache-control"), Some("no-cache"));
    assert_eq!(response.header("content-length"), Some("5"));
    let etag = response.header("etag").unwrap().to_owned();
    assert!(etag.starts_with('"') && etag.ends_with('"') && etag.len() == 45);
    assert_hardened(&response);

    client
        .send(&format!(
            "GET /{id} HTTP/1.1\r\nIf-None-Match: {etag}\r\n\r\n"
        ))
        .await;
    let again = client.read(false).await;
    assert_eq!(again.status, 304);
    assert_eq!(again.header("etag"), Some(etag.as_str()));
    assert_eq!(again.header("content-length"), None);
    assert_hardened(&again);

    client
        .send(&format!(
            "GET /{id}?a=1 HTTP/1.1\r\nIf-None-Match: {etag}\r\n\r\n"
        ))
        .await;
    assert_eq!(client.read(false).await.status, 304);
}

#[tokio::test]
async fn fills_placeholders_and_takes_the_type_from_the_file_name() {
    let plane = Plane::start().await;
    let id = plane
        .route(
            r#"{"host":"{{host}}","port":{{port}},"x":"{{x}}"}"#,
            "text/plain",
        )
        .await;
    let mut client = plane.connect().await;

    let response = client
        .get(&format!("/{id}/conf%2Ejson?port=8080&host=a%20b&port=9090"))
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, r#"{"host":"a b","port":9090,"x":"{{x}}"}"#);
    assert_eq!(response.header("content-type"), Some("application/json"));
    assert_eq!(response.header("content-length"), Some("38"));

    let unknown = client.get(&format!("/{id}/file.unknownext")).await;
    assert_eq!(unknown.header("content-type"), Some("text/plain"));

    let etag = response.header("etag").unwrap().to_owned();
    for (query, status) in [
        ("port=8080&host=a%20b&port=9090", 304),
        ("port=8080&host=a%20b&port=9091", 200),
    ] {
        client
            .send(&format!(
                "GET /{id}?{query} HTTP/1.1\r\nIf-None-Match: {etag}\r\n\r\n"
            ))
            .await;
        assert_eq!(client.read(false).await.status, status, "{query}");
    }
}

#[tokio::test]
async fn a_long_rendered_body_arrives_whole() {
    let plane = Plane::start().await;
    let value = "v".repeat(9000);
    // Pieces past slice limit: short ones, values, and literals too long to join.
    let long = "L".repeat(STEP + 1);
    let part = |v: &str| {
        let short: String = (0..150).map(|i| format!("{i}={v};")).collect();
        format!("{short}{long}{v}{short}{v}{long}")
    };
    let id = plane.route(&part("{{v}}"), "text/plain").await;
    let expected = part(&value);
    let mut client = plane.connect().await;

    // Second answer comes from worker's own reference. Short request behind each shows framing held.
    for _ in 0..2 {
        client
            .send(&format!(
                "GET /{id}?v={value} HTTP/1.1\r\n\r\nHEAD /{id}?v={value} HTTP/1.1\r\n\r\nGET /{id}?v= HTTP/1.1\r\n\r\n"
            ))
            .await;
        let whole = client.read(false).await;
        assert!(whole.body == expected, "body differs");
        let head = client.read(true).await;
        assert_eq!(
            head.header("content-length"),
            Some(expected.len().to_string().as_str())
        );
        assert!(client.read(false).await.body == part(""), "body differs");
    }
}

#[tokio::test]
async fn a_body_at_the_joining_limit_arrives_whole() {
    let plane = Plane::start().await;
    let value = "v".repeat(MAX_JOINED / 128);
    let mut client = plane.connect().await;
    // They fill limit exactly, then pass it.
    for end in ["", "!"] {
        let source = format!("{}{}{end}", "{{a}}".repeat(MAX_PIECES), "{{v}}".repeat(128));
        let id = plane.route(&source, "text/plain").await;
        client
            .send(&format!("GET /{id}?a=x&v={value} HTTP/1.1\r\n\r\n"))
            .await;
        let expected = source.replace("{{a}}", "x").replace("{{v}}", &value);
        assert!(client.read(false).await.body == expected, "body differs");
    }
}

#[test]
fn a_rendered_body_is_joined_in_bounded_steps() {
    let signer = IdSigner::new("delivery-test-secret-0123456789abcdef");
    let source = format!("{}{}", "{{v}}".repeat(80), "ab{{v}}".repeat(80));
    let snippet = CachedSnippet::new(
        DeliveryRecord {
            content: source.clone(),
            content_type: "text/plain".to_owned(),
            cache_mode: CacheMode::Mutable,
            target_hash: "h".repeat(64),
        },
        &signer,
    );
    let value = "x".repeat(15_000);
    let query = format!("v={value}");
    let values = snippet.template.resolve(&snippet.content, &query);
    let (mut cursor, mut body) = (Cursor::default(), Vec::new());
    let mut joined = Vec::with_capacity(STEP);
    loop {
        join_pieces(&snippet, &values, &mut cursor, &mut joined, STEP);
        if joined.is_empty() {
            break;
        }
        assert!(joined.len() <= STEP);
        body.extend_from_slice(&joined);
    }
    assert!(body == source.replace("{{v}}", &value).into_bytes());
    assert!(body.len() > 4 * STEP, "more than a few steps");
    assert_eq!(joined.capacity(), STEP);
}

#[tokio::test]
async fn a_response_larger_than_the_socket_buffer_arrives_whole() {
    let plane = Plane::start().await;
    let half = 1 << 20;
    let template = format!("{}{{{{v}}}}{}", "a".repeat(half), "b".repeat(half));
    let expected = format!("{}MIDDLE{}", "a".repeat(half), "b".repeat(half));
    let id = plane.route(&template, "text/plain").await;
    let mut client = plane.connect().await;

    // Three before first read: no write takes whole response, and both ways to resume are used.
    let request = format!("GET /{id}?v=MIDDLE HTTP/1.1\r\n\r\n");
    client.send(&request.repeat(3)).await;
    for _ in 0..3 {
        let response = client.read(false).await;
        assert_eq!(response.status, 200);
        assert!(response.body == expected, "body differs");
    }
}

#[tokio::test]
async fn joins_the_pieces_beyond_the_slice_limit() {
    let plane = Plane::start().await;
    let template: String = (0..200).map(|i| format!("{i}={{{{v}}}};")).collect();
    let expected: String = (0..200).map(|i| format!("{i}=ok;")).collect();
    let id = plane.route(&template, "text/plain").await;
    let mut client = plane.connect().await;

    let response = client.get(&format!("/{id}?v=ok")).await;
    assert_eq!(response.body, expected);
    assert_eq!(
        response.header("content-length"),
        Some(expected.len().to_string().as_str())
    );
}

#[tokio::test]
async fn a_content_id_is_immutable_and_its_own_validator() {
    let plane = Plane::start().await;
    let id = plane.version("pinned").await;
    let mut client = plane.connect().await;

    let response = client.get(&format!("/{id}")).await;
    assert_eq!((response.status, response.body.as_str()), (200, "pinned"));
    assert_eq!(response.header("etag"), Some(format!("\"{id}\"").as_str()));
    assert_eq!(
        response.header("cache-control"),
        Some("public, max-age=31536000, immutable")
    );

    // Not even cached.
    let uncached = plane.state.signer.content_id("never loaded");
    client
        .send(&format!(
            "GET /{uncached} HTTP/1.1\r\nIf-None-Match:  \"{uncached}\" \r\n\r\n"
        ))
        .await;
    let response = client.read(false).await;
    assert_eq!(response.status, 304);
    assert_eq!(
        response.header("etag"),
        Some(format!("\"{uncached}\"").as_str())
    );
}

#[tokio::test]
async fn head_sends_the_head_only_and_keeps_the_connection_in_step() {
    let plane = Plane::start().await;
    let id = plane.route("twelve bytes", "text/plain").await;
    let mut client = plane.connect().await;

    client.send(&format!("HEAD /{id} HTTP/1.1\r\n\r\n")).await;
    let head = client.read(true).await;
    assert_eq!(head.status, 200);
    assert_eq!(head.header("content-length"), Some("12"));
    assert_eq!(client.get(&format!("/{id}")).await.body, "twelve bytes");
}

#[tokio::test]
async fn answers_pipelined_and_split_requests_in_order() {
    let plane = Plane::start().await;
    let (a, b) = (
        plane.route("first", "text/plain").await,
        plane.route("second", "text/plain").await,
    );
    let mut client = plane.connect().await;

    client
        .send(&format!(
            "GET /{a} HTTP/1.1\r\n\r\nGET /{b} HTTP/1.1\r\n\r\n"
        ))
        .await;
    assert_eq!(client.read(false).await.body, "first");
    assert_eq!(client.read(false).await.body, "second");

    let request = format!("GET /{b} HTTP/1.1\r\nHost: t\r\n\r\n");
    let (front, back) = request.split_at(40);
    client.send(front).await;
    tokio::time::sleep(Duration::from_millis(30)).await;
    client.send(back).await;
    assert_eq!(client.read(false).await.body, "second");
}

#[tokio::test]
async fn unknown_shapes_and_forged_ids_are_the_same_404() {
    let plane = Plane::start().await;
    let id = plane.route("x", "text/plain").await;
    let mut client = plane.connect().await;

    let mut forged = id.clone().into_bytes();
    forged[10] = if forged[10] == b'A' { b'B' } else { b'A' };
    let forged = String::from_utf8(forged).unwrap();
    for target in [
        format!("/{forged}"),
        "/".to_owned(),
        "/short".to_owned(),
        format!("/{id}/"),
        format!("/{id}/a/b"),
        "http://t/absolute".to_owned(),
    ] {
        let response = client.get(&target).await;
        assert_eq!(response.status, 404, "{target}");
        assert_eq!(response.header("content-length"), Some("0"));
        assert_hardened(&response);
    }
    assert_eq!(client.get(&format!("/{id}")).await.body, "x");
}

#[tokio::test]
async fn a_valid_id_that_cannot_be_loaded_is_a_500() {
    let plane = Plane::start().await;
    let mut client = plane.connect().await;
    let response = client
        .get(&format!("/{}", plane.state.signer.random_id()))
        .await;
    assert_eq!(response.status, 500);
    assert_hardened(&response);
}

#[tokio::test]
async fn refuses_and_closes_on_requests_it_does_not_serve() {
    let plane = Plane::start().await;
    let id = plane.route("x", "text/plain").await;
    let oversized = format!(
        "GET /{id} HTTP/1.1\r\nx-pad: {}\r\n\r\n",
        "a".repeat(http::MAX_HEAD)
    );
    let cases = [
        (format!("POST /{id} HTTP/1.1\r\n\r\n"), 405),
        (
            format!("GET /{id} HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"),
            400,
        ),
        (
            format!("GET /{id} HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"),
            400,
        ),
        ("PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_owned(), 400),
        (oversized, 431),
    ];
    for (raw, status) in cases {
        let mut client = plane.connect().await;
        client.send(&raw).await;
        let response = client.read(false).await;
        assert_eq!(response.status, status, "{:?}", &raw[..raw.len().min(40)]);
        assert_eq!(response.header("connection"), Some("close"));
        assert_hardened(&response);
        assert!(client.closed().await, "must close after {status}");
        if status == 405 {
            assert_eq!(response.header("allow"), Some("GET, HEAD"));
        }
    }
}

#[tokio::test]
async fn closes_when_the_client_asks_or_speaks_http_1_0() {
    let plane = Plane::start().await;
    let id = plane.route("x", "text/plain").await;
    let etag = plane.connect().await.get(&format!("/{id}")).await;
    let etag = etag.header("etag").unwrap();
    for (request, answer) in [
        (
            format!("GET /{id} HTTP/1.1\r\nConnection: close\r\n\r\n"),
            (200, "x"),
        ),
        (format!("GET /{id} HTTP/1.0\r\n\r\n"), (200, "x")),
        (
            format!("GET /{id} HTTP/1.0\r\nIf-None-Match: {etag}\r\n\r\n"),
            (304, ""),
        ),
    ] {
        let mut client = plane.connect().await;
        client.send(&request).await;
        let response = client.read(false).await;
        assert_eq!((response.status, response.body.as_str()), answer);
        assert_eq!(response.header("connection"), Some("close"));
        assert!(client.closed().await);
    }
}

#[tokio::test]
async fn shutdown_closes_idle_connections_and_returns() {
    let mut plane = Plane::start().await;
    let id = plane.route("x", "text/plain").await;
    let mut client = plane.connect().await;
    assert_eq!(client.get(&format!("/{id}")).await.status, 200);

    plane.stop.take().unwrap().send(()).unwrap();
    assert!(client.closed().await);
    tokio::time::timeout(Duration::from_secs(5), &mut plane.served)
        .await
        .expect("serve must return once connections are closed")
        .unwrap();
    assert!(TcpStream::connect(plane.addr).await.is_err());
}

/// Client asks again and again, and reads later.
#[tokio::test]
async fn an_answer_waits_until_the_socket_takes_it() {
    let plane = Plane::start().await;
    let text = "x".repeat(5000);
    let id = plane.route(&text, "text/plain").await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (stream, _) = listener.accept().await.unwrap();
    let raw = format!("GET /{id} HTTP/1.1\r\n\r\n");
    let Parsed::Complete(request, _) = http::parse(raw.as_bytes()) else {
        panic!("a whole request");
    };
    let mut head = Vec::new();
    // From now on thread has entry at hand, and tries to write at once.
    respond(&stream, &plane.state, &request, &mut head, false)
        .await
        .unwrap();
    let mut before = 0;
    while tokio::time::timeout(Duration::from_millis(100), stream.writable())
        .await
        .is_ok()
    {
        for filler in [&[b'-'; 1 << 16][..], b"-"] {
            while let Ok(taken) = stream.try_write(filler) {
                before += taken;
            }
        }
    }
    let first = head.len() + text.len();
    let mut read = vec![0; first + before + first];
    let (answered, got) = tokio::join!(
        respond(&stream, &plane.state, &request, &mut head, false),
        client.read_exact(&mut read)
    );
    answered.unwrap();
    got.unwrap();
    let answer = &read[first + before..];
    assert!(answer.starts_with(b"HTTP/1.1 200 OK\r\n") && answer.ends_with(text.as_bytes()));
}

#[tokio::test]
async fn a_client_that_leaves_inside_an_answer_takes_its_connection_with_it() {
    let mut plane = Plane::start().await;
    let id = plane.route(&"x".repeat(16 << 20), "text/plain").await;
    let mut client = plane.connect().await;
    client.send(&format!("GET /{id} HTTP/1.1\r\n\r\n")).await;
    assert!(client.fill().await > 0);
    drop(client);
    plane.stop.take().unwrap().send(()).unwrap();
    // Before patience with open connections ends.
    tokio::time::timeout(crate::GRACE / 2, &mut plane.served)
        .await
        .expect("connection is still there")
        .unwrap();
}

#[tokio::test]
async fn a_connection_in_use_stays_and_an_idle_one_ends() {
    let plane = Plane::start().await;
    let id = plane.route("x", "text/plain").await;
    let mut client = plane.connect().await;
    let end = Instant::now() + IDLE_TIMEOUT * 3 / 2;
    while Instant::now() < end {
        assert_eq!(client.get(&format!("/{id}")).await.body, "x");
        tokio::time::sleep(IDLE_TIMEOUT / 20).await;
    }
    let last = Instant::now();
    assert!(client.closed().await);
    assert!(
        last.elapsed() > IDLE_TIMEOUT * 3 / 4,
        "{:?}",
        last.elapsed()
    );
}

/// Each byte is progress, but whole head has a time limit.
#[tokio::test]
async fn a_head_that_never_ends_is_cut_off() {
    let plane = Plane::start().await;
    let mut client = plane.connect().await;
    let began = Instant::now();
    client.send("GET / HTTP/1.1\r\nx: ").await;
    let (mut reading, mut writing) = client.stream.split();
    let mut byte = [0];
    let closed = loop {
        tokio::select! {
            read = reading.read(&mut byte) => break read,
            () = tokio::time::sleep(HEAD_TIMEOUT / 20) => {
                let _ = writing.write_all(b"y").await;
            }
        }
        assert!(began.elapsed() < IDLE_TIMEOUT * 3 / 4, "still open");
    };
    assert_eq!(closed.unwrap_or(0), 0);
    assert!(
        began.elapsed() > HEAD_TIMEOUT * 3 / 4,
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn path_is_an_id_and_at_most_one_more_segment() {
    assert_eq!(split_path("/abc"), Some(("abc", None)));
    assert_eq!(split_path("/abc/f.txt"), Some(("abc", Some("f.txt"))));
    assert_eq!(split_path("/abc/"), None);
    assert_eq!(split_path("/abc/d/e"), None);
    assert_eq!(split_path("abc"), None);
}
