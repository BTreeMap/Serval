//! The Data Plane: public snippet delivery over HTTP/1.1.
//!
//! One request costs one `recv`, one `writev` and no heap allocation when the
//! snippet is cached and has no placeholder to fill. The steps, in order:
//!
//! 1. Parse the request head in place ([`http::parse`]).
//! 2. Admission: the id must be well formed and carry a valid MAC. Anything
//!    else is a `404` before any cache or database work.
//! 3. A content id whose `If-None-Match` names it is a `304` at once.
//! 4. Take the entry from the cache. A miss loads on the runtime that owns
//!    the database connections and is shared by concurrent requests.
//! 5. Compare the validator, then answer `304`, or `200` with the body sent
//!    as slices of the cached content and of the decoded query values.

mod http;

use std::future::Future;
use std::io::{self, IoSlice};
use std::sync::Arc;
use std::time::Duration;

use arrayvec::ArrayVec;
use tokio::io::AsyncReadExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::cache::CachedSnippet;
use crate::crypto::ID_LEN;
use crate::db::models::{CacheMode, RouteId};
use crate::state::DeliveryState;
use http::{Fields, Parsed, Request, Status};

/// How long a connection may sit between requests.
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a client may take to send one request head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
/// Body pieces sent as separate slices; further pieces are joined first.
const MAX_PIECES: usize = 64;

/// Accept connections on `listener` until `shutdown` resolves, then let open
/// connections finish the request they are answering.
pub async fn serve(
    listener: TcpListener,
    state: DeliveryState,
    shutdown: impl Future<Output = ()>,
) {
    let state = Arc::new(state);
    let (stop, stopped) = watch::channel(false);
    let (open, mut all_closed) = mpsc::channel::<()>(1);
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    tokio::spawn(connection(stream, state.clone(), stopped.clone(), open.clone()));
                }
                Err(error) => {
                    // Usually out of file descriptors: give closes a moment.
                    tracing::warn!(%error, "data plane accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        }
    }
    drop(listener);
    let _ = stop.send(true);
    drop(open);
    let _ = all_closed.recv().await;
}

/// Run one single-threaded [`serve`] loop per listener, each on its own
/// thread. With one `SO_REUSEPORT` listener per CPU, a connection stays on the
/// core that accepted it. Workers stop once `stop` turns true.
pub fn spawn_workers(
    listeners: Vec<std::net::TcpListener>,
    state: &DeliveryState,
    stop: &watch::Receiver<bool>,
) -> io::Result<Vec<std::thread::JoinHandle<()>>> {
    listeners
        .into_iter()
        .enumerate()
        .map(|(index, listener)| {
            let (state, mut stop) = (state.clone(), stop.clone());
            std::thread::Builder::new()
                .name(format!("serval-data-{index}"))
                .spawn(move || {
                    let runtime = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("data plane runtime");
                    runtime.block_on(async move {
                        let listener =
                            TcpListener::from_std(listener).expect("data plane listener");
                        let stopped = async move {
                            let _ = stop.wait_for(|&stop| stop).await;
                        };
                        serve(listener, state, stopped).await;
                    });
                })
        })
        .collect()
}

async fn connection(
    mut stream: TcpStream,
    state: Arc<DeliveryState>,
    mut stop: watch::Receiver<bool>,
    _open: mpsc::Sender<()>,
) {
    let mut buf = vec![0u8; 4096];
    let (mut start, mut filled) = (0, 0);
    let mut head = Vec::with_capacity(512);
    let mut draining = *stop.borrow();
    // One timer per connection. It is re-armed when it fires early, not on
    // every request, so a busy connection costs no timer work.
    let mut deadline = Instant::now() + IDLE_TIMEOUT;
    let mut head_began: Option<Instant> = None;
    let timer = tokio::time::sleep_until(deadline);
    tokio::pin!(timer);

    loop {
        match http::parse(&buf[start..filled]) {
            Parsed::Complete(request, len) => {
                let close = draining || !request.keep_alive;
                if respond(&stream, &state, &request, &mut head, close)
                    .await
                    .is_err()
                    || close
                {
                    return;
                }
                start += len;
                if start == filled {
                    (start, filled) = (0, 0);
                }
                head_began = None;
                deadline = Instant::now() + IDLE_TIMEOUT;
                continue;
            }
            Parsed::Refused(status) => {
                let _ = plain(&stream, &mut head, status, true).await;
                return;
            }
            Parsed::Partial => {}
        }
        if draining && start == filled {
            return;
        }
        if filled - start >= http::MAX_HEAD {
            let _ = plain(&stream, &mut head, Status::HeadersTooLarge, true).await;
            return;
        }
        if start > 0 {
            buf.copy_within(start..filled, 0);
            (start, filled) = (0, filled - start);
        }
        if filled == buf.len() {
            buf.resize((buf.len() * 2).min(http::MAX_HEAD), 0);
        }
        if filled > 0 {
            let limit = *head_began.get_or_insert_with(Instant::now) + HEAD_TIMEOUT;
            if limit < deadline {
                deadline = limit;
                timer.as_mut().reset(deadline);
            }
        }

        tokio::select! {
            biased;
            // `read`, not `try_read`: after a short read tokio knows the
            // socket is drained and skips the `recv` that would say so.
            read = stream.read(&mut buf[filled..]) => match read {
                Ok(0) | Err(_) => return,
                Ok(read) => filled += read,
            },
            () = &mut timer => {
                if Instant::now() >= deadline {
                    return;
                }
                timer.as_mut().reset(deadline);
            }
            _ = stop.changed(), if !draining => draining = true,
        }
    }
}

/// Answer one request.
async fn respond(
    stream: &TcpStream,
    state: &DeliveryState,
    request: &Request<'_>,
    head: &mut Vec<u8>,
    close: bool,
) -> io::Result<()> {
    let (path, query) = request
        .target
        .split_once('?')
        .unwrap_or((request.target, ""));
    let Some((raw_id, filename)) = split_path(path) else {
        return plain(stream, head, Status::NotFound, close).await;
    };
    // Shape first, then the keyed MAC: a forged or enumerated id stops here,
    // and looks the same as one that does not exist.
    let Ok(id) = RouteId::parse(raw_id) else {
        return plain(stream, head, Status::NotFound, close).await;
    };
    if !state.signer.verify(raw_id) {
        return plain(stream, head, Status::NotFound, close).await;
    }

    let mut etag = ArrayVec::<u8, { ID_LEN + 2 }>::new();
    let quoted_id = |etag: &mut ArrayVec<u8, { ID_LEN + 2 }>| {
        etag.push(b'"');
        etag.try_extend_from_slice(raw_id.as_bytes())
            .expect("id fits");
        etag.push(b'"');
    };
    let validator = request.if_none_match;
    // A content id is its own validator, so this needs no lookup.
    if validator.is_some_and(|value| names_id(value, raw_id)) {
        quoted_id(&mut etag);
        return not_modified(stream, head, &etag, CacheMode::Immutable, close).await;
    }

    let snippet = match load(state, id).await {
        Ok(snippet) => snippet,
        Err(status) => return plain(stream, head, status, close).await,
    };
    match snippet.cache_mode {
        CacheMode::Immutable => quoted_id(&mut etag),
        CacheMode::Mutable => etag
            .try_extend_from_slice(
                &state
                    .signer
                    .etag_bytes(&snippet.target_hash, query.as_bytes()),
            )
            .expect("etag fits"),
    }
    if validator.is_some_and(|value| value == etag.as_slice()) {
        return not_modified(stream, head, &etag, snippet.cache_mode, close).await;
    }

    let mime = filename.and_then(guess_mime);
    let content_type = match &mime {
        Some(mime) => mime.as_ref().as_bytes(),
        None => snippet.content_type.as_bytes(),
    };

    // Slot 0 is the head. The body follows as slices of the cached content
    // and of the decoded values; nothing is copied unless there are more
    // pieces than slots, and then only the surplus is.
    let content: &str = &snippet.content;
    let mut length = 0;
    let mut surplus = Vec::new();
    let values;
    let mut slices = ArrayVec::<IoSlice<'_>, { MAX_PIECES + 2 }>::new();
    slices.push(IoSlice::new(&[]));
    if query.is_empty() || snippet.template.is_static() {
        length = content.len();
        slices.push(IoSlice::new(content.as_bytes()));
    } else {
        values = snippet.template.resolve(content, query);
        snippet.template.render(content, &values, |piece| {
            length += piece.len();
            if slices.len() <= MAX_PIECES {
                slices.push(IoSlice::new(piece));
            } else {
                surplus.extend_from_slice(piece);
            }
        });
    }
    if !surplus.is_empty() {
        slices.push(IoSlice::new(&surplus));
    }

    http::head(
        head,
        Status::Ok,
        &Fields {
            content_type: Some(content_type),
            cache_control: Some(cache_control(snippet.cache_mode)),
            etag: Some(&etag),
            content_length: Some(length),
            close,
        },
    );
    slices[0] = IoSlice::new(head);
    let end = if request.head_only { 1 } else { slices.len() };
    http::write_all(stream, &mut slices[..end]).await
}

/// The cached entry for a verified id, loading it on a miss.
async fn load(state: &DeliveryState, id: RouteId) -> Result<Arc<CachedSnippet>, Status> {
    if let Some(hit) = state.cache.get(&id).await {
        return Ok(hit);
    }
    enum Failure {
        NotFound,
        Database(sqlx::Error),
    }
    let (cache, repo) = (state.cache.clone(), state.repo.clone());
    let loaded = state
        .loader
        .spawn(async move {
            cache
                .get_or_load(&id, || async {
                    match repo.fetch_for_delivery(&id).await {
                        Ok(Some(record)) => Ok(CachedSnippet::from(record)),
                        Ok(None) => Err(Failure::NotFound),
                        Err(error) => Err(Failure::Database(error)),
                    }
                })
                .await
        })
        .await;
    match loaded {
        Ok(Ok(snippet)) => Ok(snippet),
        Ok(Err(failure)) => match &*failure {
            Failure::NotFound => Err(Status::NotFound),
            Failure::Database(error) => {
                tracing::error!(%error, "data plane delivery query failed");
                Err(Status::Internal)
            }
        },
        Err(error) => {
            tracing::error!(%error, "data plane load task failed");
            Err(Status::Internal)
        }
    }
}

async fn not_modified(
    stream: &TcpStream,
    head: &mut Vec<u8>,
    etag: &[u8],
    mode: CacheMode,
    close: bool,
) -> io::Result<()> {
    let fields = Fields {
        cache_control: Some(cache_control(mode)),
        etag: Some(etag),
        close,
        ..Fields::default()
    };
    http::head(head, Status::NotModified, &fields);
    http::write_all(stream, &mut [IoSlice::new(head)]).await
}

/// A response with no body and no entity headers.
async fn plain(
    stream: &TcpStream,
    head: &mut Vec<u8>,
    status: Status,
    close: bool,
) -> io::Result<()> {
    let fields = Fields {
        content_length: Some(0),
        close,
        ..Fields::default()
    };
    http::head(head, status, &fields);
    http::write_all(stream, &mut [IoSlice::new(head)]).await
}

/// `/{id}` or `/{id}/{filename}`.
fn split_path(path: &str) -> Option<(&str, Option<&str>)> {
    let rest = path.strip_prefix('/')?;
    match rest.split_once('/') {
        None => Some((rest, None)),
        Some((id, name)) if !name.is_empty() && !name.contains('/') => Some((id, Some(name))),
        Some(_) => None,
    }
}

/// The type the file name's extension stands for. The name is cosmetic: it
/// never affects which content is served.
fn guess_mime(filename: &str) -> Option<mime_guess::Mime> {
    let name = percent_encoding::percent_decode_str(filename).decode_utf8_lossy();
    mime_guess::from_path(&*name).first()
}

/// Whether an `If-None-Match` value is exactly `"<id>"`.
fn names_id(value: &[u8], raw_id: &str) -> bool {
    let value = value.trim_ascii();
    value.len() == ID_LEN + 2
        && value[0] == b'"'
        && value[ID_LEN + 1] == b'"'
        && &value[1..=ID_LEN] == raw_id.as_bytes()
}

/// A content id never changes, so any cache may keep it for a year. A live
/// route may be stored but must be revalidated: invalidation here cannot
/// reach a cache in front of this server, and the strong ETag makes the
/// check a cheap `304`.
fn cache_control(mode: CacheMode) -> &'static str {
    match mode {
        CacheMode::Immutable => "public, max-age=31536000, immutable",
        CacheMode::Mutable => "no-cache",
    }
}

#[cfg(test)]
mod tests;
