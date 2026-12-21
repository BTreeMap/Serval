//! The Data Plane: public snippet delivery over HTTP/1.1.
//!
//! One request costs one `recv`, one `writev` and no heap allocation when the
//! snippet is cached and has no placeholder to fill. The steps, in order:
//!
//! 1. Parse the request head in place ([`http::parse`]).
//! 2. Admission: the id must be well formed and carry a valid MAC. Anything
//!    else is a `404` before any cache or database work.
//! 3. A content id whose `If-None-Match` names it is a `304` at once.
//! 4. Find the entry: the worker's own reference first, then the shared
//!    cache. A miss loads on the runtime that owns the database connections
//!    and is shared by concurrent requests.
//! 5. Compare the validator, then answer `304`, or `200` with the body sent
//!    as slices of the cached content and of the query values.
//!
//! With the worker's own reference, steps 4 and 5 and the `writev` are one
//! synchronous call that writes no memory another core reads.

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
use crate::db::models::{CacheMode, RouteId};
use crate::renderer::Values;
use crate::state::DeliveryState;
use http::{Fields, Parsed, Request, Status, Tag};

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
    // Made once: a new `changed` per request would take the lock that all
    // connections of all workers share.
    let stopped = stop.changed();
    tokio::pin!(timer, stopped);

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
            _ = &mut stopped, if !draining => draining = true,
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

    // A content id is its own validator, so this needs no lookup.
    let own = Tag::Id(id.as_bytes());
    if request
        .if_none_match
        .is_some_and(|value| own.matches(value))
    {
        return not_modified(stream, head, own, CacheMode::Immutable, close).await;
    }

    let mut reply = Reply {
        head,
        values: Values::default(),
        surplus: Vec::new(),
        body: Body::None,
        total: 0,
    };
    let ask = Ask {
        request,
        id: &id,
        filename,
        query,
        close,
    };
    // The common case ends here: the worker's own reference, one `writev`.
    let first = state.cache.near(&id, |snippet| {
        reply.prepare(state, &ask, snippet);
        match stream.try_write_vectored(&reply.slices(snippet)) {
            Ok(sent) if sent == reply.total => Ok(None),
            Ok(sent) => Ok(Some((snippet.clone(), sent))),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                Ok(Some((snippet.clone(), 0)))
            }
            Err(error) => Err(error),
        }
    });
    let (snippet, sent) = match first {
        Some(Ok(None)) => return Ok(()),
        Some(Ok(Some(unfinished))) => unfinished,
        Some(Err(error)) => return Err(error),
        None => {
            let snippet = match load(state, id).await {
                Ok(snippet) => snippet,
                Err(status) => return plain(stream, reply.head, status, close).await,
            };
            state.cache.keep(&id, &snippet);
            reply.prepare(state, &ask, &snippet);
            (snippet, 0)
        }
    };
    let mut slices = reply.slices(&snippet);
    let mut rest = &mut slices[..];
    IoSlice::advance_slices(&mut rest, sent);
    http::write_all(stream, rest).await
}

/// The parts of a request that shape its response.
struct Ask<'r> {
    request: &'r Request<'r>,
    id: &'r RouteId,
    filename: Option<&'r str>,
    query: &'r str,
    close: bool,
}

enum Body {
    None,
    Whole,
    Rendered,
}

/// One response, held as what its slices point into. Preparing it and
/// slicing it are apart so that the slices can be made again, without the
/// work, when the first write did not take everything.
struct Reply<'r> {
    head: &'r mut Vec<u8>,
    values: Values<'r>,
    /// The pieces beyond [`MAX_PIECES`], joined.
    surplus: Vec<u8>,
    body: Body,
    /// Bytes on the wire.
    total: usize,
}

impl<'r> Reply<'r> {
    /// Decide the status and format the head: `304` when the validator
    /// matches, else `200`.
    fn prepare(&mut self, state: &DeliveryState, ask: &Ask<'r>, snippet: &CachedSnippet) {
        // The query changes the body only if there is a placeholder to
        // fill. Otherwise the tag worked out at load is the tag.
        let rendered = !ask.query.is_empty() && !snippet.template.is_static();
        let keyed;
        let etag = match snippet.cache_mode {
            CacheMode::Immutable => Tag::Id(ask.id.as_bytes()),
            CacheMode::Mutable if rendered => {
                keyed = state
                    .signer
                    .etag_bytes(&snippet.target_hash, ask.query.as_bytes());
                Tag::Hash(&keyed)
            }
            CacheMode::Mutable => Tag::Hash(&snippet.etag),
        };
        if ask
            .request
            .if_none_match
            .is_some_and(|value| etag.matches(value))
        {
            let fields = Fields {
                cache: Some(snippet.cache_mode),
                etag: Some(etag),
                close: ask.close,
                ..Fields::default()
            };
            http::head(self.head, Status::NotModified, &fields);
            (self.body, self.total) = (Body::None, self.head.len());
            return;
        }

        let content: &str = &snippet.content;
        let mut length = 0;
        if rendered {
            self.values = snippet.template.resolve(content, ask.query);
            self.surplus.clear();
            let (mut pieces, surplus) = (0, &mut self.surplus);
            snippet.template.render(content, &self.values, |piece| {
                length += piece.len();
                pieces += 1;
                if pieces > MAX_PIECES {
                    surplus.extend_from_slice(piece);
                }
            });
        } else {
            length = content.len();
        }

        let mime = ask.filename.and_then(guess_mime);
        let content_type = match &mime {
            Some(mime) => mime.as_ref().as_bytes(),
            None => snippet.content_type.as_bytes(),
        };
        http::head(
            self.head,
            Status::Ok,
            &Fields {
                content_type: Some(content_type),
                cache: Some(snippet.cache_mode),
                etag: Some(etag),
                content_length: Some(length),
                close: ask.close,
            },
        );
        self.total = self.head.len();
        self.body = if ask.request.head_only {
            Body::None
        } else {
            self.total += length;
            if rendered {
                Body::Rendered
            } else {
                Body::Whole
            }
        };
    }

    /// The head, then the body as slices of the cached content and of the
    /// decoded values. Nothing is copied here.
    fn slices<'a>(
        &'a self,
        snippet: &'a CachedSnippet,
    ) -> ArrayVec<IoSlice<'a>, { MAX_PIECES + 2 }> {
        let mut slices = ArrayVec::new();
        slices.push(IoSlice::new(self.head));
        match self.body {
            Body::None => {}
            Body::Whole => slices.push(IoSlice::new(snippet.content.as_bytes())),
            Body::Rendered => {
                snippet
                    .template
                    .render(&snippet.content, &self.values, |piece| {
                        if slices.len() <= MAX_PIECES {
                            slices.push(IoSlice::new(piece));
                        }
                    });
                if !self.surplus.is_empty() {
                    slices.push(IoSlice::new(&self.surplus));
                }
            }
        }
        slices
    }
}

/// The cached entry for a verified id, loading it on a miss.
async fn load(state: &DeliveryState, id: RouteId) -> Result<Arc<CachedSnippet>, Status> {
    enum Failure {
        NotFound,
        Database(sqlx::Error),
        Task(tokio::task::JoinError),
    }
    // One cache lookup per request. moka counts every lookup toward a key's
    // frequency, so a second one on each miss makes cold keys look popular
    // and pushes warm ones out under memory pressure. The fetch and the work
    // of building the entry run on the runtime that owns the database pool.
    let loaded = state
        .cache
        .get_or_load(&id, || {
            let (repo, signer) = (state.repo.clone(), state.signer.clone());
            let fetch = state.loader.spawn(async move {
                match repo.fetch_for_delivery(&id).await {
                    Ok(Some(record)) => Ok(CachedSnippet::new(record, &signer)),
                    Ok(None) => Err(Failure::NotFound),
                    Err(error) => Err(Failure::Database(error)),
                }
            });
            async move {
                fetch
                    .await
                    .unwrap_or_else(|error| Err(Failure::Task(error)))
            }
        })
        .await;
    loaded.map_err(|failure| match &*failure {
        Failure::NotFound => Status::NotFound,
        Failure::Database(error) => {
            tracing::error!(%error, "data plane delivery query failed");
            Status::Internal
        }
        Failure::Task(error) => {
            tracing::error!(%error, "data plane load task failed");
            Status::Internal
        }
    })
}

async fn not_modified(
    stream: &TcpStream,
    head: &mut Vec<u8>,
    etag: Tag<'_>,
    mode: CacheMode,
    close: bool,
) -> io::Result<()> {
    let fields = Fields {
        cache: Some(mode),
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
/// A content id never changes, so any cache may keep it for a year. A live
/// route may be stored but must be revalidated: invalidation here cannot
/// reach a cache in front of this server, and the strong ETag makes the
/// check a cheap `304`.
#[cfg(test)]
mod tests;
