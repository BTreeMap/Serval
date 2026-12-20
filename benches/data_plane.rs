//! CPU time the Data Plane spends per request, by scenario.
//!
//! One worker thread serves a filled cache; no database is involved. Raw
//! HTTP/1.1 clients drive it in a closed loop from another thread, and the
//! worker's own CPU time is read from `/proc`. Requests per second depend on
//! the client and on whoever shares the machine; CPU per request does not, so
//! that is the number to compare between changes. The user share is the
//! server's own code. The kernel share is the TCP stack and, on loopback,
//! includes delivering each response to the client's socket.
//!
//! Each scenario is then replayed against the floor: a bare `epoll` loop that
//! answers every read with the same bytes the Data Plane sent, without looking
//! at the request. It makes the same system calls, so its cost is what one
//! request and one response cost on this kernel, and the gap to it is what
//! the Data Plane adds.
//!
//! A shared machine only ever adds time, so each number is the best of
//! `BENCH_ROUNDS` (default 5) runs of `BENCH_SECS` (default 1), with the
//! Data Plane and the floor taking turns. `BENCH_CONNS` (default 32) sets the
//! connections; `BENCH_ONLY` keeps the scenarios whose name contains it.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("this benchmark reads per-thread CPU time from /proc and runs on Linux only");
}

#[cfg(target_os = "linux")]
fn main() {
    linux::run();
}

#[cfg(target_os = "linux")]
mod linux {
    use std::convert::Infallible;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use serval::cache::{CachedSnippet, DeliveryCache};
    use serval::crypto::IdSigner;
    use serval::db::Repository;
    use serval::db::models::{CacheMode, DeliveryRecord, RouteId};
    use serval::delivery;
    use serval::state::DeliveryState;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::sync::watch;

    const WORKER: &str = "serval-data-0";
    const FLOOR: &str = "serval-floor";
    /// The header set a Cloudflare tunnel sends with a plain `curl` request.
    const HEADERS: &str = "Host: t.example.org\r\nUser-Agent: curl/8.14.1\r\nAccept: */*\r\n\
Accept-Encoding: gzip, br\r\nCdn-Loop: cloudflare; loops=1\r\nCf-Connecting-Ip: 203.0.113.7\r\n\
Cf-Ipcountry: CA\r\nCf-Ray: 8f2a1b3c4d5e6f70-YYZ\r\nCf-Visitor: {\"scheme\":\"https\"}\r\n\
X-Forwarded-For: 203.0.113.7\r\nX-Forwarded-Proto: https\r\n";
    const QUERY: &str = "host=edge-7.example.net&port=8443&user=joe&token=0f9e8d7c6b5a4f3e2d1c\
&region=yyz&mode=tunnel&mtu=1380&name=home%20lab";

    struct Scenario {
        name: &'static str,
        request: Vec<u8>,
        status: &'static str,
        body: Option<usize>,
    }

    fn request(target: &str, extra: &str) -> Vec<u8> {
        format!("GET {target} HTTP/1.1\r\n{HEADERS}{extra}\r\n").into_bytes()
    }

    fn config_text() -> String {
        let line =
            "server = 192.0.2.10:8443 ; weight = 10 ; mode = tunnel ; comment = lorem ipsum\n";
        line.repeat(20 * 1024 / line.len() + 1)[..20 * 1024].to_owned()
    }

    /// 20 KiB with eight placeholders spread through it.
    fn config_template() -> String {
        let text = config_text();
        let keys = [
            "host", "port", "user", "token", "region", "mode", "mtu", "name",
        ];
        let step = text.len() / keys.len();
        keys.iter()
            .enumerate()
            .map(|(i, key)| format!("{}{{{{{key}}}}}", &text[i * step..(i + 1) * step]))
            .collect()
    }

    /// CPU time of one thread of this process: (total, user, kernel), in
    /// nanoseconds. The split has scheduler-tick resolution.
    fn thread_cpu(tid: u32) -> (u64, u64, u64) {
        let total = std::fs::read_to_string(format!("/proc/self/task/{tid}/schedstat")).unwrap();
        let total = total.split_whitespace().next().unwrap().parse().unwrap();
        let stat = std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).unwrap();
        let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..]
            .split_whitespace()
            .collect();
        let tick = 1_000_000_000 / 100;
        let ticks = |index: usize| fields[index].parse::<u64>().unwrap() * tick;
        (total, ticks(11), ticks(12))
    }

    /// The worker names itself once it runs, which can be after `spawn`
    /// returns, so look until the name shows.
    fn thread_named(name: &str) -> u32 {
        let find = || {
            std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
                .find(|tid| {
                    std::fs::read_to_string(format!("/proc/self/task/{tid}/comm"))
                        .is_ok_and(|comm| comm.trim() == name)
                })
        };
        for _ in 0..1000 {
            if let Some(tid) = find() {
                return tid;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no thread named {name}");
    }

    /// One request and its whole response. Returns the status line, the head
    /// and the body length.
    async fn exchange(
        stream: &mut TcpStream,
        request: &[u8],
        buf: &mut Vec<u8>,
    ) -> (String, String, usize) {
        stream.write_all(request).await.unwrap();
        let mut filled = 0;
        let head_end = loop {
            if filled == buf.len() {
                buf.resize(buf.len() * 2, 0);
            }
            let read = stream.read(&mut buf[filled..]).await.unwrap();
            assert!(read > 0, "server closed the connection");
            filled += read;
            if let Some(at) = buf[..filled].windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let status = head.lines().next().unwrap().to_owned();
        let length = if status.contains(" 304 ") {
            0
        } else {
            head.lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .map_or(0, |value| value.parse().unwrap())
        };
        let mut received = filled - head_end;
        while received < length {
            let read = stream.read(buf).await.unwrap();
            assert!(read > 0, "server closed inside a body");
            received += read;
        }
        (status, head, length)
    }

    /// The exact bytes the server answers `request` with, head and body apart.
    fn capture(addr: SocketAddr, request: &[u8]) -> (Vec<u8>, Vec<u8>) {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream.write_all(request).unwrap();
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 65536];
        loop {
            let read = stream.read(&mut chunk).unwrap();
            assert!(read > 0, "server closed the connection");
            bytes.extend_from_slice(&chunk[..read]);
            let Some(at) = bytes.windows(4).position(|w| w == b"\r\n\r\n") else {
                continue;
            };
            let head = String::from_utf8_lossy(&bytes[..at + 4]).into_owned();
            let length = if head.starts_with("HTTP/1.1 304") {
                0
            } else {
                head.lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map_or(0, |value| value.parse().unwrap())
            };
            if bytes.len() == at + 4 + length {
                let body = bytes.split_off(at + 4);
                return (bytes, body);
            }
        }
    }

    /// The floor: one thread, one `epoll` set, and for every read one `writev`
    /// of a fixed response. No parsing, no lookup, no runtime.
    fn floor(head: Vec<u8>, body: Vec<u8>, stop: Arc<AtomicBool>) -> SocketAddr {
        use std::os::fd::{AsRawFd, IntoRawFd};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::Builder::new()
            .name(FLOOR.to_owned())
            .spawn(move || unsafe {
                let poll = libc::epoll_create1(0);
                let watch = |fd: i32| {
                    let mut event = libc::epoll_event {
                        events: libc::EPOLLIN as u32,
                        u64: fd as u64,
                    };
                    libc::epoll_ctl(poll, libc::EPOLL_CTL_ADD, fd, &mut event);
                };
                let accepting = listener.as_raw_fd();
                watch(accepting);
                let mut events = [libc::epoll_event { events: 0, u64: 0 }; 256];
                let mut request = [0u8; 4096];
                while !stop.load(Ordering::Relaxed) {
                    let ready = libc::epoll_wait(poll, events.as_mut_ptr(), 256, 50);
                    for event in &events[..ready.max(0) as usize] {
                        let fd = event.u64 as i32;
                        if fd == accepting {
                            while let Ok((stream, _)) = listener.accept() {
                                stream.set_nonblocking(true).unwrap();
                                stream.set_nodelay(true).unwrap();
                                watch(stream.into_raw_fd());
                            }
                            continue;
                        }
                        let read = libc::recv(fd, request.as_mut_ptr().cast(), request.len(), 0);
                        if read == 0 {
                            libc::close(fd);
                            continue;
                        }
                        if read < 0 {
                            continue;
                        }
                        let (mut head, mut body) = (&head[..], &body[..]);
                        while !head.is_empty() || !body.is_empty() {
                            let slices = [
                                libc::iovec {
                                    iov_base: head.as_ptr() as *mut _,
                                    iov_len: head.len(),
                                },
                                libc::iovec {
                                    iov_base: body.as_ptr() as *mut _,
                                    iov_len: body.len(),
                                },
                            ];
                            let sent = libc::writev(fd, slices.as_ptr(), 2);
                            if sent < 0 {
                                let mut wait = libc::pollfd {
                                    fd,
                                    events: libc::POLLOUT,
                                    revents: 0,
                                };
                                libc::poll(&mut wait, 1, 1000);
                                continue;
                            }
                            let sent = sent as usize;
                            let from_head = sent.min(head.len());
                            head = &head[from_head..];
                            body = &body[sent - from_head..];
                        }
                    }
                }
                libc::close(poll);
            })
            .unwrap();
        addr
    }

    /// (CPU, user, kernel) in microseconds per request, requests per second,
    /// and the share of the interval the thread was busy.
    fn measure(
        addr: SocketAddr,
        tid: u32,
        scenario: &Arc<Scenario>,
        conns: usize,
        secs: f64,
    ) -> [f64; 5] {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut probe = TcpStream::connect(addr).await.unwrap();
            let (status, _, length) =
                exchange(&mut probe, &scenario.request, &mut vec![0; 65536]).await;
            assert!(
                status.contains(scenario.status),
                "{}: {status}",
                scenario.name
            );
            if let Some(expected) = scenario.body {
                assert_eq!(length, expected, "{}", scenario.name);
            }

            let stop = Arc::new(AtomicBool::new(false));
            let done = Arc::new(AtomicU64::new(0));
            let clients: Vec<_> = (0..conns)
                .map(|_| {
                    let (scenario, stop, done) = (scenario.clone(), stop.clone(), done.clone());
                    tokio::spawn(async move {
                        let mut stream = TcpStream::connect(addr).await.unwrap();
                        stream.set_nodelay(true).unwrap();
                        let mut buf = vec![0; 65536];
                        while !stop.load(Ordering::Relaxed) {
                            exchange(&mut stream, &scenario.request, &mut buf).await;
                            done.fetch_add(1, Ordering::Relaxed);
                        }
                    })
                })
                .collect();

            tokio::time::sleep(Duration::from_millis(300)).await;
            let (cpu0, count0, started) = (
                thread_cpu(tid),
                done.load(Ordering::Relaxed),
                Instant::now(),
            );
            tokio::time::sleep(Duration::from_secs_f64(secs)).await;
            let (cpu1, count1, elapsed) = (
                thread_cpu(tid),
                done.load(Ordering::Relaxed),
                started.elapsed(),
            );
            stop.store(true, Ordering::Relaxed);
            for client in clients {
                let _ = client.await;
            }

            let requests = (count1 - count0) as f64;
            let micros = |after: u64, before: u64| (after - before) as f64 / requests / 1000.0;
            [
                micros(cpu1.0, cpu0.0),
                micros(cpu1.1, cpu0.1),
                micros(cpu1.2, cpu0.2),
                requests / elapsed.as_secs_f64(),
                100.0 * (cpu1.0 - cpu0.0) as f64 / elapsed.as_nanos() as f64,
            ]
        })
    }

    pub fn run() {
        let setting = |name: &str, default: f64| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let (secs, conns, rounds) = (
            setting("BENCH_SECS", 1.0),
            setting("BENCH_CONNS", 32.0) as usize,
            setting("BENCH_ROUNDS", 5.0) as usize,
        );
        let only = std::env::var("BENCH_ONLY").ok();

        let signer = IdSigner::new("data-plane-benchmark-secret-0123456789abcdef");
        let contents = [
            "Hello {{tenant}} on {{port}}".to_owned(),
            config_text(),
            config_template(),
        ];
        let ids: Vec<String> = contents.iter().map(|_| signer.random_id()).collect();

        // The cache is filled on this runtime, which also stands in for the
        // one that would load misses. The worker runs on its own thread.
        let main = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (_stop, stopped) = watch::channel(false);
        let addr = main.block_on(async {
            let pool = sqlx::postgres::PgPoolOptions::new()
                .connect_lazy("postgres://u:p@127.0.0.1:1/d")
                .unwrap();
            let cache = DeliveryCache::new(64 << 20);
            for (id, content) in ids.iter().zip(&contents) {
                let record = DeliveryRecord {
                    content: content.clone(),
                    content_type: "text/plain; charset=utf-8".to_owned(),
                    cache_mode: CacheMode::Mutable,
                    target_hash: signer.content_id(content),
                };
                cache
                    .get_or_load(&RouteId::parse(id).unwrap(), || async {
                        Ok::<_, Infallible>(CachedSnippet::new(record.clone(), &signer))
                    })
                    .await
                    .unwrap();
            }
            let state = DeliveryState {
                repo: Repository::new(pool),
                cache,
                signer: signer.clone(),
                loader: tokio::runtime::Handle::current(),
            };
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            delivery::spawn_workers(vec![listener], &state, &stopped).unwrap();
            addr
        });
        let tid = thread_named(WORKER);

        let etag = main.block_on(async {
            let mut stream = TcpStream::connect(addr).await.unwrap();
            let get = request(&format!("/{}", ids[1]), "");
            let (_, head, _) = exchange(&mut stream, &get, &mut vec![0; 65536]).await;
            head.lines()
                .find_map(|line| line.strip_prefix("etag: "))
                .unwrap()
                .to_owned()
        });
        let forged = "A".repeat(64);
        let scenarios = [
            Scenario {
                name: "small templated",
                request: request(&format!("/{}?tenant=acme&port=8080", ids[0]), ""),
                status: " 200 ",
                body: Some(18),
            },
            Scenario {
                name: "20K static",
                request: request(&format!("/{}", ids[1]), ""),
                status: " 200 ",
                body: Some(contents[1].len()),
            },
            Scenario {
                name: "20K static + query",
                request: request(&format!("/{}?v=1", ids[1]), ""),
                status: " 200 ",
                body: Some(contents[1].len()),
            },
            Scenario {
                name: "20K templated",
                request: request(&format!("/{}/conf.yaml?{QUERY}", ids[2]), ""),
                status: " 200 ",
                body: None,
            },
            Scenario {
                name: "304 revalidation",
                request: request(
                    &format!("/{}", ids[1]),
                    &format!("If-None-Match: {etag}\r\n"),
                ),
                status: " 304 ",
                body: None,
            },
            Scenario {
                name: "forged id",
                request: request(&format!("/{forged}"), ""),
                status: " 404 ",
                body: None,
            },
        ];

        println!(
            "Data Plane CPU per request (us), one worker thread, {conns} connections, best of {rounds} x {secs} s"
        );
        println!(
            "floor = the same bytes from a bare epoll loop: one recv, one writev, no other work"
        );
        println!(
            "{:<20} {:>6} {:>6} {:>6} {:>8} | {:>6} {:>6} {:>6} | {:>6} {:>6}",
            "scenario",
            "cpu",
            "user",
            "kernel",
            "req/s",
            "floor",
            "user",
            "kernel",
            "over",
            "ratio"
        );
        for scenario in scenarios {
            if only
                .as_deref()
                .is_some_and(|only| !scenario.name.contains(only))
            {
                continue;
            }
            let scenario = Arc::new(scenario);
            let (head, body) = capture(addr, &scenario.request);
            let stop = Arc::new(AtomicBool::new(false));
            let floor_addr = floor(head, body, stop.clone());
            let floor_tid = thread_named(FLOOR);
            let best = |best: [f64; 5], run: [f64; 5]| if run[0] < best[0] { run } else { best };
            let (mut ours, mut floor) = ([f64::MAX; 5], [f64::MAX; 5]);
            for _ in 0..rounds {
                ours = best(ours, measure(addr, tid, &scenario, conns, secs));
                floor = best(
                    floor,
                    measure(floor_addr, floor_tid, &scenario, conns, secs),
                );
            }
            stop.store(true, Ordering::Relaxed);
            while std::fs::read_dir("/proc/self/task").unwrap().any(|entry| {
                entry
                    .ok()
                    .and_then(|entry| std::fs::read_to_string(entry.path().join("comm")).ok())
                    .is_some_and(|comm| comm.trim() == FLOOR)
            }) {
                std::thread::sleep(Duration::from_millis(5));
            }

            println!(
                "{:<20} {:>6.2} {:>6.2} {:>6.2} {:>8.0} | {:>6.2} {:>6.2} {:>6.2} | {:>6.2} {:>5.2}x",
                scenario.name,
                ours[0],
                ours[1],
                ours[2],
                ours[3],
                floor[0],
                floor[1],
                floor[2],
                ours[0] - floor[0],
                ours[0] / floor[0],
            );
        }
    }
}
