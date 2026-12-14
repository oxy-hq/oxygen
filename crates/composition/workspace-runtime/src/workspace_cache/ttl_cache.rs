//! `TtlCache<V>`: a per-workspace TTL cache, keyed on the workspace id.
//!
//! Generic and app-agnostic. It lived in `oxy_surface_core::workspace_cache` until
//! depth E10, when [`super::WorkspaceContextCache`] was its last user and it
//! moved here beside it.
//!
//! Staleness: TTL bounds how long a cached entry can lag the input it was
//! built from. Explicit invalidation is the primary freshness mechanism; the
//! TTL is a safety net.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use uuid::Uuid;

pub struct TtlCache<V: Send + Sync + 'static> {
    ttl: Duration,
    inner: Mutex<HashMap<Uuid, Entry<V>>>,
}

struct Entry<V> {
    built_at: Instant,
    /// What the value was built FROM, for [`TtlCache::get_or_build_tagged`].
    /// `None` for an entry written by the untagged API.
    tag: Option<Uuid>,
    value: Arc<V>,
}

impl<V: Send + Sync + 'static> TtlCache<V> {
    pub fn with_ttl(ttl: Duration) -> Arc<Self> {
        Arc::new(Self {
            ttl,
            inner: Mutex::new(HashMap::new()),
        })
    }

    pub fn lookup(&self, key: Uuid) -> Option<Arc<V>> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(entry) = guard.get(&key) else {
            return None;
        };
        if entry.built_at.elapsed() >= self.ttl {
            guard.remove(&key);
            return None;
        }
        Some(entry.value.clone())
    }

    pub fn remove(&self, key: Uuid) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.remove(&key);
    }

    pub fn insert(&self, key: Uuid, value: Arc<V>) {
        self.insert_tagged(key, None, value);
    }

    /// [`Self::insert`], recording the `tag` the value was built from.
    pub fn insert_tagged(&self, key: Uuid, tag: Option<Uuid>, value: Arc<V>) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.insert(
            key,
            Entry {
                built_at: Instant::now(),
                tag,
                value,
            },
        );
    }

    /// [`Self::lookup`], where an entry built from a different `tag` is a miss
    /// (and is dropped, exactly like an expired one).
    pub fn lookup_tagged(&self, key: Uuid, tag: Option<Uuid>) -> Option<Arc<V>> {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = guard.get(&key)?;
        if entry.built_at.elapsed() >= self.ttl || entry.tag != tag {
            guard.remove(&key);
            return None;
        }
        Some(entry.value.clone())
    }

    /// Look up; on miss run `build` outside the lock and (if it succeeds)
    /// insert. Concurrent misses are tolerated — last writer wins, which
    /// is idempotent for the cached value.
    pub async fn get_or_build<F, Fut>(&self, key: Uuid, build: F) -> Option<Arc<V>>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<Arc<V>>>,
    {
        if let Some(v) = self.lookup(key) {
            return Some(v);
        }
        let v = build().await?;
        self.insert(key, v.clone());
        Some(v)
    }

    /// [`Self::get_or_build`] for a value that is a function of some versioned
    /// input — the worker's workspace context is a function of the promoted
    /// revision. `tag` names the version the caller sees NOW; an entry built
    /// from another one counts as expired, so a change of input is picked up on
    /// the next lookup instead of after the TTL.
    ///
    /// The tag must be something the caller reads, not something derived from
    /// the cached value: a derived tag that can legitimately differ from the
    /// input (a last-known-good revision pinned in place of a broken promoted
    /// one) would never match and rebuild on every lookup.
    pub async fn get_or_build_tagged<F, Fut>(
        &self,
        key: Uuid,
        tag: Option<Uuid>,
        build: F,
    ) -> Option<Arc<V>>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Option<Arc<V>>>,
    {
        if let Some(v) = self.lookup_tagged(key, tag) {
            return Some(v);
        }
        let v = build().await?;
        self.insert_tagged(key, tag, v.clone());
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn hit_within_ttl_avoids_rebuild() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(Duration::from_secs(60));
        let key = Uuid::new_v4();
        let calls = Arc::new(AtomicUsize::new(0));

        let v1 = {
            let c = calls.clone();
            cache
                .get_or_build(key, || async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    Some(Arc::new(7u32))
                })
                .await
                .unwrap()
        };
        assert_eq!(*v1, 7);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Second call hits the cache; builder must not run.
        let v2 = cache
            .get_or_build(key, || async {
                panic!("builder must not be invoked on cache hit");
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&v1, &v2), "same Arc returned");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    /// Long enough that the "still cached" lookup right after an insert cannot
    /// outlive it on a loaded runner: the expiry clock is `std::time::Instant`,
    /// so it cannot be paused. At 40 ms that lookup missed in CI.
    const SHORT_TTL: Duration = Duration::from_millis(500);
    const PAST_SHORT_TTL: Duration = Duration::from_millis(600);

    #[tokio::test]
    async fn ttl_expiration_forces_rebuild() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(SHORT_TTL);
        let key = Uuid::new_v4();
        cache.insert(key, Arc::new(1));
        assert!(cache.lookup(key).is_some());
        tokio::time::sleep(PAST_SHORT_TTL).await;
        assert!(cache.lookup(key).is_none(), "expired entry must be gone");
    }

    #[tokio::test]
    async fn distinct_keys_are_isolated() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(Duration::from_secs(60));
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        cache.insert(a, Arc::new(1));
        cache.insert(b, Arc::new(2));
        assert_eq!(*cache.lookup(a).unwrap(), 1);
        assert_eq!(*cache.lookup(b).unwrap(), 2);
    }

    #[tokio::test]
    async fn same_tag_hits_and_a_changed_tag_rebuilds() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(Duration::from_secs(60));
        let key = Uuid::new_v4();
        let r1 = Some(Uuid::new_v4());
        let r2 = Some(Uuid::new_v4());

        let v1 = cache
            .get_or_build_tagged(key, r1, || async { Some(Arc::new(1u32)) })
            .await
            .unwrap();
        let again = cache
            .get_or_build_tagged(key, r1, || async {
                panic!("same tag within the TTL must hit");
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&v1, &again));

        // The input moved on well inside the TTL: the old entry is a miss.
        let v2 = cache
            .get_or_build_tagged(key, r2, || async { Some(Arc::new(2u32)) })
            .await
            .unwrap();
        assert_eq!(
            *v2, 2,
            "a changed tag must rebuild, not serve the old value"
        );
        assert_eq!(*cache.lookup_tagged(key, r2).unwrap(), 2);
        assert!(
            cache.lookup_tagged(key, r1).is_none(),
            "the old tag no longer matches"
        );
    }

    #[tokio::test]
    async fn tag_from_some_to_none_and_back_rebuilds() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(Duration::from_secs(60));
        let key = Uuid::new_v4();
        let r1 = Some(Uuid::new_v4());
        cache.insert_tagged(key, None, Arc::new(0));
        assert!(cache.lookup_tagged(key, r1).is_none(), "None != Some");
        cache.insert_tagged(key, r1, Arc::new(1));
        assert!(cache.lookup_tagged(key, None).is_none(), "Some != None");
    }

    #[tokio::test]
    async fn tagged_entry_still_expires_on_ttl() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(SHORT_TTL);
        let key = Uuid::new_v4();
        let r1 = Some(Uuid::new_v4());
        cache.insert_tagged(key, r1, Arc::new(1));
        assert!(cache.lookup_tagged(key, r1).is_some());
        tokio::time::sleep(PAST_SHORT_TTL).await;
        assert!(cache.lookup_tagged(key, r1).is_none());
    }

    #[tokio::test]
    async fn failed_build_is_not_cached() {
        let cache: Arc<TtlCache<u32>> = TtlCache::with_ttl(Duration::from_secs(60));
        let key = Uuid::new_v4();
        let calls = Arc::new(AtomicUsize::new(0));

        for _ in 0..3 {
            let c = calls.clone();
            let r = cache
                .get_or_build(key, || async move {
                    c.fetch_add(1, Ordering::SeqCst);
                    None
                })
                .await;
            assert!(r.is_none());
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            3,
            "None results are not memoized, so each call re-runs the builder"
        );
    }
}
