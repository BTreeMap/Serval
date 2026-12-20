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
//! `BENCH_SECS` (default 3) and `BENCH_CONNS` (default 32) size each run;
//! `BENCH_ONLY` keeps the scenarios whose name contains it.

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
    fn worker_tid() -> u32 {
        let find = || {
            std::fs::read_dir("/proc/self/task")
                .unwrap()
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok())
                .find(|tid| {
                    std::fs::read_to_string(format!("/proc/self/task/{tid}/comm"))
                        .is_ok_and(|comm| comm.trim() == WORKER)
                })
        };
        for _ in 0..1000 {
            if let Some(tid) = find() {
                return tid;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("no thread named {WORKER}");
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

    fn measure(addr: SocketAddr, tid: u32, scenario: Scenario, conns: usize, secs: f64) {
        let scenario = Arc::new(scenario);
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

            tokio::time::sleep(Duration::from_millis(700)).await;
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
            println!(
                "{:<20} {:>7.2} {:>7.2} {:>7.2} {:>10.0} {:>5.0}%",
                scenario.name,
                micros(cpu1.0, cpu0.0),
                micros(cpu1.1, cpu0.1),
                micros(cpu1.2, cpu0.2),
                requests / elapsed.as_secs_f64(),
                100.0 * (cpu1.0 - cpu0.0) as f64 / elapsed.as_nanos() as f64,
            );
        });
    }

    pub fn run() {
        let setting = |name: &str, default: f64| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let (secs, conns) = (
            setting("BENCH_SECS", 3.0),
            setting("BENCH_CONNS", 32.0) as usize,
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
                        Ok::<_, Infallible>(CachedSnippet::from(record.clone()))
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
        let tid = worker_tid();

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
            "Data Plane CPU per request, one worker thread, {conns} connections, {secs} s each"
        );
        println!(
            "{:<20} {:>7} {:>7} {:>7} {:>10} {:>6}",
            "scenario", "us/req", "user", "kernel", "req/s", "busy"
        );
        for scenario in scenarios {
            if only
                .as_deref()
                .is_none_or(|only| scenario.name.contains(only))
            {
                measure(addr, tid, scenario, conns, secs);
            }
        }
    }
}
