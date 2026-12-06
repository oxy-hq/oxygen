//! This process's result cache: the lookup a route call makes before it runs
//! ([`begin`]), the store after it ran ([`put`]), and the two ways a write
//! reaches it ([`apply`], [`reset`]).
//!
//! **Inert for now.** Every lookup answers [`Flight::Run`], nothing is
//! stored and nothing is dropped, so a function behaves exactly as without a
//! read plane. The cache behind these signatures replaces the bodies.

use std::sync::Arc;

use oxy_shared::read_plane::Invalidation;

use super::key::{FnCacheEntry, FnCacheKey};

/// What a lookup tells the caller to do.
#[derive(Debug)]
pub enum Flight {
    /// Answer with this stored result; do not run.
    Hit(Arc<FnCacheEntry>),
    /// Run, then [`put`] the result under the guard: this caller leads, and
    /// callers of the same key that arrive meanwhile wait for it.
    Lead(LeadGuard),
    /// Run and store nothing.
    Run,
}

/// The right to store one result under one key, held from [`begin`] to
/// [`put`]. Dropped without a `put`, it stores nothing.
#[derive(Debug)]
pub struct LeadGuard {
    key: FnCacheKey,
}

impl LeadGuard {
    /// The key this guard may store under.
    pub fn key(&self) -> &FnCacheKey {
        &self.key
    }
}

/// Look `_k` up. Inert: always [`Flight::Run`].
pub async fn begin(_k: &FnCacheKey) -> Flight {
    Flight::Run
}

/// Store `_e` under the guard's key, unless a relation it read was written
/// since [`begin`]. Inert: stores nothing.
pub fn put(_g: LeadGuard, _e: FnCacheEntry) {}

/// Drop every stored result `_i` invalidates; answers how many. Inert: 0.
pub fn apply(_i: &Invalidation) -> usize {
    0
}

/// Drop every stored result: an invalidation may have been missed. Inert.
pub fn reset() {}

/// Whether this process's invalidation listener is attached: a result may be
/// served from the cache only while it is (the listener, `serve::fn_events`,
/// says so on every attach and detach). Inert.
pub fn set_listener_attached(_attached: bool) {}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use oxy_shared::read_plane::{ReadSet, Scope};
    use uuid::Uuid;

    use super::*;

    fn key() -> FnCacheKey {
        FnCacheKey {
            project_id: Uuid::nil(),
            app_id: Uuid::nil(),
            env: "production".into(),
            pin_scope: String::new(),
            build_id: Uuid::nil(),
            function: "orders".into(),
            viewer: [0; 32],
            body: super::super::key::body_digest(b"{}"),
        }
    }

    /// No behaviour until the cache lands: every lookup runs, and a write
    /// drops nothing.
    #[tokio::test]
    async fn the_stubs_run_everything_and_store_nothing() {
        assert!(matches!(begin(&key()).await, Flight::Run));
        let guard = LeadGuard { key: key() };
        assert_eq!(guard.key(), &key());
        let now = Instant::now();
        put(
            guard,
            FnCacheEntry {
                body: bytes::Bytes::from_static(b"[]"),
                http_status: 200,
                etag: "\"x\"".into(),
                read_set: ReadSet::default(),
                stored_at: now,
                expires_at: now,
            },
        );
        assert!(matches!(begin(&key()).await, Flight::Run));
        let invalidation = Invalidation {
            v: oxy_shared::read_plane::INVALIDATION_VERSION,
            project_id: Uuid::nil(),
            source: "function".into(),
            scope: Scope::Project,
        };
        assert_eq!(apply(&invalidation), 0);
        reset();
    }
}
