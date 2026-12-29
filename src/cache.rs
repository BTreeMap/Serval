//! Bounded by bytes, never by count. No TTL: entry is current until write evicts it.
//!
//! Load that began before a write must not outlive it. Write advances id's epoch, then evicts.
//! Entry carries epoch at which its load began, reader refuses older one.

use std::cell::RefCell;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::http::HeaderValue;
use moka::future::Cache;

use crate::crypto::{ETAG_HEADER_LEN, IdSigner};
use crate::db::models::{CacheMode, DeliveryRecord, RouteId};
use crate::renderer::Template;

#[derive(Debug)]
pub struct CachedSnippet {
    pub content: Box<str>,
    pub template: Template,
    pub content_type: HeaderValue,
    pub cache_mode: CacheMode,
    /// Before query fills a placeholder.
    pub etag: [u8; ETAG_HEADER_LEN],
    /// Write epoch when its load began.
    stamp: u64,
}

impl CachedSnippet {
    fn weight(&self) -> u32 {
        /// This struct, its `Arc`, moka's key and node: measured, with mimalloc.
        const OVERHEAD: usize = 448;
        let bytes = self.content.len()
            + self.template.heap_bytes()
            + self.content_type.as_bytes().len()
            + OVERHEAD;
        bytes.min(u32::MAX as usize) as u32
    }
}

impl CachedSnippet {
    /// Work that no request changes is done here, once.
    #[must_use]
    pub fn new(record: DeliveryRecord, signer: &IdSigner) -> Self {
        let content_type = content_type_header(&record.content_type);
        Self {
            template: Template::compile(&record.content),
            etag: signer.etag(record.target_hash.as_bytes(), content_type.as_bytes()),
            content: record.content.into_boxed_str(),
            content_type,
            cache_mode: record.cache_mode,
            stamp: 0,
        }
    }
}

fn content_type_header(content_type: &str) -> HeaderValue {
    HeaderValue::from_str(content_type)
        .unwrap_or_else(|_| HeaderValue::from_static("text/plain; charset=utf-8"))
}

#[derive(Clone)]
pub struct DeliveryCache {
    inner: Cache<RouteId, Arc<CachedSnippet>>,
    /// Shared by ids of same slot: write to one makes others reload once.
    epochs: Arc<[AtomicU64; EPOCH_SLOTS]>,
    near_budget: u64,
}

const EPOCH_SLOTS: usize = 1024;
const NEAR_SLOTS: usize = 256;
/// Then one hit goes through moka, so it still sees use.
const NEAR_USES: u32 = 64;

/// Hit writes no memory other cores read: no reference count, no access log.
#[derive(Default)]
struct Near {
    slots: Vec<Option<NearSlot>>,
    bytes: u64,
}

struct NearSlot {
    /// Thread can serve several caches.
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

    /// Epoch check hides entry on every thread as soon as it is written.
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

    /// `entry` must come from [`Self::get_or_load`]. All threads together keep an eighth of byte budget.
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

    /// Misses on one id share one load. `Err` is not cached, so unknown id costs no memory.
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
            // Load began before a write this call must see.
            self.inner.invalidate(id).await;
        }
    }

    #[cfg(test)]
    async fn get(&self, id: &RouteId) -> Option<Arc<CachedSnippet>> {
        let entry = self.inner.get(id).await?;
        (entry.stamp == self.epoch(id).load(Ordering::Acquire)).then_some(entry)
    }

    pub async fn invalidate(&self, id: &RouteId) {
        self.epoch(id).fetch_add(1, Ordering::AcqRel);
        self.inner.invalidate(id).await;
    }

    /// For tests: moka evicts later by itself.
    #[cfg(test)]
    async fn sync(&self) {
        self.inner.run_pending_tasks().await;
    }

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

    fn test_id() -> RouteId {
        let signer = IdSigner::new("cache-test-secret-cache-test-secret");
        RouteId::from_signed(signer.random_id())
    }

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
        assert!(DeliveryCache::new(1 << 20).near(&id, |_| ()).is_none());

        cache.keep(&id, &entry);
        let hits = (0..NEAR_USES + 8)
            .filter(|_| cache.near(&id, |_| ()).is_some())
            .count();
        assert_eq!(hits, NEAR_USES as usize);

        cache.keep(&id, &entry);
        cache.invalidate(&id).await;
        assert!(cache.near(&id, |_| ()).is_none());

        let small = DeliveryCache::new(64);
        small.keep(&id, &entry);
        assert!(small.near(&id, |_| ()).is_none());
    }

    /// What thread holds is counted, and stays within its share of budget, whatever comes and goes.
    #[tokio::test]
    async fn a_thread_keeps_no_more_than_its_share() {
        let cache = DeliveryCache {
            near_budget: 20_000,
            ..DeliveryCache::new(1 << 20)
        };
        let text = |n: usize| "x".repeat(300 + 700 * (n % 7)) + &"{{name}}".repeat(n % 3);
        let mut most = 0;
        for n in 0..5000 {
            let id = test_id();
            let load = || async { Ok::<_, Infallible>(snippet(&text(n), CacheMode::Mutable)) };
            let entry = cache.get_or_load(&id, load).await.unwrap();
            cache.keep(&id, &entry);
            if n % 5 == 0 {
                cache.invalidate(&id).await;
                assert!(cache.near(&id, |_| ()).is_none());
            }
            NEAR.with_borrow(|near| {
                let held = near.slots.iter().flatten().map(|s| s.entry.weight());
                assert_eq!(near.bytes, held.map(u64::from).sum::<u64>());
                assert!(near.bytes <= cache.near_budget, "{} bytes", near.bytes);
                most = most.max(near.bytes);
            });
        }
        assert!(most > cache.near_budget / 4 * 3, "{most} bytes at most");
    }

    #[test]
    fn an_entry_weighs_what_it_holds() {
        let plain = snippet(&"x".repeat(10_000), CacheMode::Mutable).weight();
        let filled = snippet(&"{{names}}{{other}} ".repeat(500), CacheMode::Mutable);
        // Each place of 1,000 has two offsets.
        let places = 1000 * 2 * size_of::<u32>();
        assert!((10_400..10_600).contains(&plain), "{plain}");
        assert!(filled.weight() as usize > filled.content.len() + places + 400);
    }

    #[tokio::test]
    async fn load_that_raced_a_write_is_not_kept() {
        let cache = DeliveryCache::new(1 << 20);
        let id = test_id();

        // Write lands while load is under way, after it read "old".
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

        let err = cache
            .get_or_load(&id, || {
                std::future::ready(Result::<CachedSnippet, _>::Err(TestError::NotFound))
            })
            .await
            .unwrap_err();
        assert_eq!(*err, TestError::NotFound);
        assert_eq!(cache.entry_count().await, 0, "negatives are not stored");

        let ok = cache
            .get_or_load(&id, ok_loader("now here", CacheMode::Mutable))
            .await
            .unwrap();
        assert_eq!(&*ok.content, "now here");
    }

    #[tokio::test]
    async fn byte_budget_evicts_large_entries() {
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
