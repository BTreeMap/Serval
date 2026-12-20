//! The Data Plane delivery cache.
//!
//! # Why this differs from a naive entry-count cache
//!
//! Serval's payloads are large and highly variable (≈20 KiB average, often
//! more). Bounding the cache by *entry count* — as is common for small, uniform
//! values — would let a handful of large snippets blow the resident set far
//! past its intended budget. We therefore bound by **total weight in bytes**
//! via a [`weigher`], so memory stays predictable regardless of payload size.
//!
//! # Invalidation is the only freshness mechanism
//!
//! The Control Plane is the **sole writer** of `routes` and `content_blocks`,
//! and `content_blocks` are immutable. Both planes share **one** cache handle in
//! **one process**, so every write invalidates exactly the entry a read would
//! observe. There is no second writer and no clock-driven divergence, so a
//! cached entry is provably current between invalidations. This removes any need
//! for TTLs, staleness windows, or background refresh: an entry leaves the cache
//! only by explicit [`DeliveryCache::invalidate`] or byte-budget pressure.
//!
//! Two properties keep the hot path cheap under read spikes:
//!
//! * **Pointer-sized reads.** The value is an [`Arc<CachedSnippet>`] whose
//!   stored content type is a prevalidated header value and whose
//!   placeholders are already located. A cache hit clones a handle, and a
//!   request neither scans nor copies the content.
//! * **Stampede coalescing.** [`Cache::get_with`] collapses a thundering herd of
//!   concurrent misses for the same id into a single database load.
//!
//! [`weigher`]: moka::future::CacheBuilder::weigher

use std::cell::RefCell;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::HeaderValue;
use moka::future::Cache;

use crate::crypto::{ETAG_HEADER_LEN, IdSigner};
use crate::db::models::{CacheMode, DeliveryRecord, RouteId};
use crate::renderer::Template;

/// An immutable, shareable snapshot of everything needed to serve a route.
///
/// The cache stores this behind an `Arc`; cloning the cache entry never copies
/// the content bytes. Build one with `From<DeliveryRecord>`, which compiles
/// `template` from `content`.
#[derive(Debug)]
pub struct CachedSnippet {
    pub content: Box<str>,
    pub template: Template,
    pub content_type: HeaderValue,
    pub cache_mode: CacheMode,
    /// The content block hash for this version. Used to compute the strong ETag.
    /// Authoritative while cached: a Control Plane write invalidates the entry,
    /// so a present entry always carries the current hash.
    pub target_hash: Box<str>,
    /// The entity tag of the unrendered content.
    pub etag: [u8; ETAG_HEADER_LEN],
    /// Write epoch of this id when the load that produced this entry began.
    stamp: u64,
}

impl CachedSnippet {
    /// Approximate heap footprint, used as the cache weight. The constant
    /// covers the `Arc` allocations, the moka key, node overhead, and the
    /// fixed-width 64-byte signed content id stored in `target_hash` (always
    /// exactly 64 chars), so only the variable-length fields are measured.
    fn weight(&self) -> u32 {
        const OVERHEAD: usize = 224;
        let bytes = self.content.len()
            + self.template.heap_bytes()
            + self.content_type.as_bytes().len()
            + OVERHEAD;
        bytes.min(u32::MAX as usize) as u32
    }
}

impl CachedSnippet {
    /// Everything about a version that requests do not change is worked out
    /// here, once: where its placeholders are, and its entity tag.
    #[must_use]
    pub fn new(record: DeliveryRecord, signer: &IdSigner) -> Self {
        Self {
            template: Template::compile(&record.content),
            etag: signer.etag_bytes(&record.target_hash, b""),
            content: record.content.into_boxed_str(),
            content_type: content_type_header(&record.content_type),
            cache_mode: record.cache_mode,
            target_hash: record.target_hash.into_boxed_str(),
            stamp: 0,
        }
    }
}

fn content_type_header(content_type: &str) -> HeaderValue {
    HeaderValue::from_str(content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("text/plain; charset=utf-8"))
}

/// The shared, byte-bounded delivery cache. Cheap to clone (`Arc` inside moka).
///
/// An entry leaves the cache only by:
/// 1. **Control Plane invalidation** — an explicit [`Self::invalidate`] call on
///    every write (the sole freshness guarantee).
/// 2. **Byte-budget pressure** — moka's weigher evicts the least-recently-used
///    entry when the total weight exceeds `byte_budget`.
///
/// There is no time-based expiry: a present entry is always current.
///
/// A load that began before a write must not be served after it. Every
/// invalidation advances a write epoch, and an entry records the epoch at
/// which its load began. A reader accepts an entry only if that stamp is not
/// older than the writes the reader must observe, so a load that raced a
/// write is used at most by requests that raced the write too.
#[derive(Clone)]
pub struct DeliveryCache {
    inner: Cache<RouteId, Arc<CachedSnippet>>,
    /// Write epochs, shared by ids that fall in the same slot. A write to one
    /// id makes the other ids of its slot reload once.
    epochs: Arc<[AtomicU64; EPOCH_SLOTS]>,
    /// Bytes one thread may keep in its own slots.
    near_budget: u64,
}

const EPOCH_SLOTS: usize = 1024;
const NEAR_SLOTS: usize = 256;
/// Hits a slot serves before the next one goes through the shared cache
/// again, so that the shared cache still sees which entries are in use.
const NEAR_USES: u32 = 64;

/// A thread's own references to entries it served lately. A hit here writes
/// no memory another core reads: no reference count, no access log.
#[derive(Default)]
struct Near {
    slots: Vec<Option<NearSlot>>,
    bytes: u64,
}

struct NearSlot {
    /// The cache the entry came from; threads can serve more than one.
    owner: usize,
    id: RouteId,
    entry: Arc<CachedSnippet>,
    uses: u32,
}

thread_local! {
    static NEAR: RefCell<Near> = RefCell::default();
}

fn near_slot(id: &RouteId) -> usize {
    let bytes = id.as_str().as_bytes();
    let word = u64::from_le_bytes(bytes[8..16].try_into().expect("ids are 64 bytes"));
    (word.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize % NEAR_SLOTS
}

impl DeliveryCache {
    /// Build a cache bounded to `byte_budget` total weight. Entries are never
    /// time-expired; freshness is guaranteed by Control Plane invalidation.
    #[must_use]
    pub fn new(byte_budget: u64) -> Self {
        let inner = Cache::builder()
            .max_capacity(byte_budget)
            .weigher(|_key: &RouteId, value: &Arc<CachedSnippet>| value.weight())
            .build();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
        Self {
            inner,
            epochs: Arc::new([const { AtomicU64::new(0) }; EPOCH_SLOTS]),
            near_budget: byte_budget / 8 / threads,
        }
    }

    fn owner(&self) -> usize {
        Arc::as_ptr(&self.epochs) as usize
    }

    /// Run `f` on this thread's own reference to a current entry, if it has
    /// one. Same freshness rule as [`Self::get`]: the entry must carry the
    /// id's present write epoch, so a write hides it at once on every thread.
    pub fn near<R>(&self, id: &RouteId, f: impl FnOnce(&Arc<CachedSnippet>) -> R) -> Option<R> {
        NEAR.with_borrow_mut(|near| {
            let found = near.slots.get_mut(near_slot(id))?;
            let slot = found.as_mut()?;
            if slot.owner != self.owner() || slot.id.as_bytes() != id.as_bytes() {
                return None;
            }
            if slot.uses == 0 || slot.entry.stamp != self.epoch(id).load(Ordering::Acquire) {
                near.bytes -= u64::from(slot.entry.weight());
                *found = None;
                return None;
            }
            slot.uses -= 1;
            Some(f(&slot.entry))
        })
    }

    /// Let this thread answer the next requests for `id` from `entry`, which
    /// must come from [`Self::get`] or [`Self::get_or_load`]. All threads
    /// together keep at most an eighth of the byte budget this way; that
    /// matters only for entries the shared cache has since evicted.
    pub fn keep(&self, id: &RouteId, entry: &Arc<CachedSnippet>) {
        let weight = u64::from(entry.weight());
        if weight > self.near_budget {
            return;
        }
        NEAR.with_borrow_mut(|near| {
            if near.slots.is_empty() {
                near.slots.resize_with(NEAR_SLOTS, || None);
            }
            let index = near_slot(id);
            if let Some(old) = near.slots[index].take() {
                near.bytes -= u64::from(old.entry.weight());
            }
            if near.bytes + weight > self.near_budget {
                near.slots.fill_with(|| None);
                near.bytes = 0;
            }
            near.slots[index] = Some(NearSlot {
                owner: self.owner(),
                id: *id,
                entry: entry.clone(),
                uses: NEAR_USES,
            });
            near.bytes += weight;
        });
    }

    fn epoch(&self, id: &RouteId) -> &AtomicU64 {
        let bytes = id.as_str().as_bytes();
        let slot = usize::from(bytes[0]) ^ usize::from(bytes[1]) << 3 ^ usize::from(bytes[2]) << 6;
        &self.epochs[slot % EPOCH_SLOTS]
    }

    /// Read through the cache, loading on a miss. Concurrent misses for the
    /// same id are coalesced by moka into a single `load` invocation.
    ///
    /// Any `Err` from `load` is propagated to every waiter and is **not**
    /// cached. Callers therefore model "route not found" as an error variant
    /// (which maps to `404`), keeping negatives out of the cache for free while
    /// still distinguishing them from genuine load failures (`500`).
    pub async fn get_or_load<F, Fut, E>(
        &self,
        id: &RouteId,
        load: F,
    ) -> Result<Arc<CachedSnippet>, Arc<E>>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<CachedSnippet, E>>,
        E: Send + Sync + 'static,
    {
        let epoch = self.epoch(id);
        let needed = epoch.load(Ordering::Acquire);
        loop {
            let stamp = epoch.load(Ordering::Acquire);
            let init = async {
                let mut snippet = load().await?;
                snippet.stamp = stamp;
                Ok(Arc::new(snippet))
            };
            let entry = self.inner.try_get_with_by_ref(id, init).await?;
            if entry.stamp >= needed {
                return Ok(entry);
            }
            // Its load began before a write this call must observe.
            self.inner.invalidate(id).await;
        }
    }

    /// A current cached entry, without loading. Never touches the database.
    pub async fn get(&self, id: &RouteId) -> Option<Arc<CachedSnippet>> {
        let entry = self.inner.get(id).await?;
        (entry.stamp == self.epoch(id).load(Ordering::Acquire)).then_some(entry)
    }

    /// Evict a route from the cache. Called by the Control Plane on every write
    /// so the next Data Plane read observes the new content immediately.
    pub async fn invalidate(&self, id: &RouteId) {
        self.epoch(id).fetch_add(1, Ordering::AcqRel);
        self.inner.invalidate(id).await;
    }

    /// Force any pending eviction/insertion bookkeeping to complete. Used by
    /// tests to make weight-based eviction observable deterministically.
    #[cfg(test)]
    async fn sync(&self) {
        self.inner.run_pending_tasks().await;
    }

    /// Current number of cached entries (after pending tasks settle).
    #[cfg(test)]
    async fn entry_count(&self) -> u64 {
        self.inner.run_pending_tasks().await;
        self.inner.entry_count()
    }
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;

    use super::*;
    use crate::crypto::IdSigner;

    fn snippet(content: &str, mode: CacheMode) -> CachedSnippet {
        CachedSnippet::new(
            DeliveryRecord {
                content: content.to_owned(),
                content_type: "text/plain; charset=utf-8".to_owned(),
                cache_mode: mode,
                target_hash: "a".repeat(64),
            },
            &IdSigner::new("cache-test-secret-0123456789abcdef"),
        )
    }

    /// Mint a fresh, valid signed route id for cache-keying in tests.
    fn test_id() -> RouteId {
        let signer = IdSigner::new("cache-test-secret-cache-test-secret");
        RouteId::from_signed(signer.random_id())
    }

    /// A loader error used to exercise the not-found / failure paths.
    #[derive(Debug, PartialEq, Eq)]
    enum TestError {
        NotFound,
    }

    fn ok_loader(
        content: &'static str,
        mode: CacheMode,
    ) -> impl Fn() -> std::future::Ready<Result<CachedSnippet, Infallible>> {
        move || std::future::ready(Ok(snippet(content, mode)))
    }

    #[tokio::test]
    async fn miss_then_hit_loads_once() {
        let cache = DeliveryCache::new(1 << 20);
        let id = test_id();

        let first = cache
            .get_or_load(&id, ok_loader("payload", CacheMode::Immutable))
            .await
            .unwrap();
        assert_eq!(&*first.content, "payload");

        // Second call must hit; the loader would return different content if run.
        let second = cache
            .get_or_load(&id, || {
                std::future::ready(Result::<_, Infallible>::Ok(snippet(
                    "SHOULD NOT LOAD",
                    CacheMode::Immutable,
                )))
            })
            .await
            .unwrap();
        assert_eq!(&*second.content, "payload");
    }

    #[tokio::test]
    async fn invalidate_forces_reload() {
        let cache = DeliveryCache::new(1 << 20);
        let id = test_id();

        cache
            .get_or_load(&id, ok_loader("v1", CacheMode::Mutable))
            .await
            .unwrap();
        cache.invalidate(&id).await;

        let reloaded = cache
            .get_or_load(&id, ok_loader("v2", CacheMode::Mutable))
            .await
            .unwrap();
        assert_eq!(&*reloaded.content, "v2", "post-invalidation read is fresh");
    }

    #[tokio::test]
    async fn a_thread_keeps_its_own_reference_until_a_write_or_its_uses_run_out() {
        let cache = DeliveryCache::new(1 << 20);
        let id = RouteId::parse(&"n".repeat(64)).unwrap();
        let load = || async { Ok::<_, Infallible>(snippet("v1", CacheMode::Mutable)) };
        assert!(cache.near(&id, |_| ()).is_none(), "nothing kept yet");

        let entry = cache.get_or_load(&id, load).await.unwrap();
        cache.keep(&id, &entry);
        assert_eq!(
            cache.near(&id, |hit| hit.content.clone()).as_deref(),
            Some("v1")
        );
        // Another cache on this thread does not see it.
        assert!(DeliveryCache::new(1 << 20).near(&id, |_| ()).is_none());

        // After its uses the shared cache is asked again.
        cache.keep(&id, &entry);
        let hits = (0..NEAR_USES + 8)
            .filter(|_| cache.near(&id, |_| ()).is_some())
            .count();
        assert_eq!(hits, NEAR_USES as usize);

        // A write hides the reference at once.
        cache.keep(&id, &entry);
        cache.invalidate(&id).await;
        assert!(cache.near(&id, |_| ()).is_none());

        // An entry over the thread's share is not kept.
        let small = DeliveryCache::new(64);
        small.keep(&id, &entry);
        assert!(small.near(&id, |_| ()).is_none());
    }

    #[tokio::test]
    async fn load_that_raced_a_write_is_not_kept() {
        let cache = DeliveryCache::new(1 << 20);
        let id = test_id();

        // The write lands while the load is in flight, after it read "old".
        let raced = cache
            .get_or_load(&id, || async {
                cache.invalidate(&id).await;
                Ok::<_, Infallible>(snippet("old", CacheMode::Mutable))
            })
            .await
            .unwrap();
        assert_eq!(
            &*raced.content, "old",
            "a request that raced the write may see either"
        );

        assert!(cache.get(&id).await.is_none(), "but no later request may");
        let after = cache
            .get_or_load(&id, ok_loader("new", CacheMode::Mutable))
            .await
            .unwrap();
        assert_eq!(&*after.content, "new");
        assert_eq!(&*cache.get(&id).await.unwrap().content, "new");
    }

    #[tokio::test]
    async fn errors_are_not_cached() {
        let cache = DeliveryCache::new(1 << 20);
        let id = test_id();

        // First load fails (e.g. route not found) — must not be cached.
        let err = cache
            .get_or_load(&id, || {
                std::future::ready(Result::<CachedSnippet, _>::Err(TestError::NotFound))
            })
            .await
            .unwrap_err();
        assert_eq!(*err, TestError::NotFound);
        assert_eq!(cache.entry_count().await, 0, "negatives are not stored");

        // A subsequent successful load now populates the entry.
        let ok = cache
            .get_or_load(&id, ok_loader("now here", CacheMode::Mutable))
            .await
            .unwrap();
        assert_eq!(&*ok.content, "now here");
    }

    #[tokio::test]
    async fn byte_budget_evicts_large_entries() {
        // Budget fits roughly two ~1 KiB entries; inserting more must evict.
        let cache = DeliveryCache::new(2_500);
        let big: &'static str = "x".repeat(1_000).leak();

        for _ in 0..10 {
            let id = test_id();
            cache
                .get_or_load(&id, ok_loader(big, CacheMode::Immutable))
                .await
                .unwrap();
        }
        cache.sync().await;

        assert!(
            cache.entry_count().await < 10,
            "weight bound must evict; got {}",
            cache.entry_count().await
        );
    }

    #[test]
    fn invalid_content_type_falls_back_when_cached() {
        let snippet = CachedSnippet::new(
            DeliveryRecord {
                content: "payload".to_owned(),
                content_type: "not\na\nheader".to_owned(),
                cache_mode: CacheMode::Mutable,
                target_hash: "a".repeat(64),
            },
            &IdSigner::new("cache-test-secret-0123456789abcdef"),
        );

        assert_eq!(
            snippet.content_type.to_str().unwrap(),
            "text/plain; charset=utf-8"
        );
    }
}
