//! Short-TTL, project-scoped result cache for the custom-app data API.
//!
//! Stores the serialized JSON response body keyed by
//! `(project_id, namespace, database, sql)` so repeat loads of the same query
//! skip the warehouse. `project_id` in the key is the multi-tenant isolation
//! boundary — results never cross tenants. A `?refresh` request bypasses it.
//!
//! Bodies are [`Bytes`], so serving one is a refcount bump, not a copy.
//! [`begin`] adds single-flight on the same full key: of N concurrent callers on
//! a cold key one leads (runs the query), the rest wait for it and are served
//! its body.
//!
//! Its callers are the data-plane routes in `oxy-api-custom-apps`
//! (`data_plane/{query,semantic_query}.rs`) and [`crate::semantic_boundary`];
//! nothing in `oxy-custom-apps` reads it, so it moved here from there
//! (`oxy_custom_apps::result_cache`, 2026-11-27, depth stage C, A1).

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use bytes::Bytes;
use lru::LruCache;
use parking_lot::Mutex;
use tokio::sync::Notify;
use uuid::Uuid;

/// The `db` partition a request's entries live under: `""` on live,
/// `staging-pin:<uuid>` on a pinned staging request. Stated once, in
/// `oxy_shared::pin_scope`, which the task-local
/// `cache_partition` also reads, so the two can never disagree.
pub use oxy_shared::pin_scope::scope_for;

const MAX_ENTRIES: usize = 2048;
/// Default freshness window. Short — custom-app dashboards want recent data;
/// this only collapses bursts (re-renders, multiple widgets, fast reloads).
const DEFAULT_TTL: Duration = Duration::from_secs(30);

type Key = (Uuid, &'static str, String, String);
type Cache = Mutex<LruCache<Key, (Instant, Bytes)>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruCache::new(NonZeroUsize::new(MAX_ENTRIES).unwrap())))
}

type Registry = Mutex<HashMap<Key, Arc<Notify>>>;

/// Keys with a leader currently computing them. Same key as the cache, so a
/// flight never spans projects.
fn inflight() -> &'static Registry {
    static INFLIGHT: OnceLock<Registry> = OnceLock::new();
    INFLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(project_id: Uuid, ns: &'static str, db: &str, sql: &str) -> Key {
    (project_id, ns, db.to_string(), sql.to_string())
}

/// Cached body if present and not past `DEFAULT_TTL`; else `None`.
pub fn get(project_id: Uuid, ns: &'static str, db: &str, sql: &str) -> Option<Bytes> {
    let mut c = cache().lock();
    let k = key(project_id, ns, db, sql);
    match c.get(&k) {
        Some((at, body)) if at.elapsed() < DEFAULT_TTL => Some(body.clone()),
        Some(_) => {
            c.pop(&k);
            None
        }
        None => None,
    }
}

pub fn put(project_id: Uuid, ns: &'static str, db: &str, sql: &str, body: Bytes) {
    cache()
        .lock()
        .put(key(project_id, ns, db, sql), (Instant::now(), body));
}

/// Proof that the holder is the one caller computing a key. Dropping it (after
/// [`put`], on an error, a panic, or a cancelled request future) removes the
/// registry entry and wakes every follower.
pub struct LeadGuard {
    key: Key,
    notify: Arc<Notify>,
}

impl Drop for LeadGuard {
    fn drop(&mut self) {
        inflight().lock().remove(&self.key);
        self.notify.notify_waiters();
    }
}

/// What [`begin`] decided.
pub enum Flight {
    /// A fresh body was cached, or the leader just stored one.
    Hit(Bytes),
    /// Nobody was computing this key: run the query, [`put`] the body, and keep
    /// the guard alive until after the put.
    Lead(LeadGuard),
    /// A leader finished without storing: run the query yourself, without
    /// leading or waiting again.
    Run,
}

/// Cache read plus single-flight for `(project_id, ns, db, sql)`.
pub async fn begin(project_id: Uuid, ns: &'static str, db: &str, sql: &str) -> Flight {
    if let Some(body) = get(project_id, ns, db, sql) {
        return Flight::Hit(body);
    }
    let k = key(project_id, ns, db, sql);
    let notify = {
        let mut reg = inflight().lock();
        // A leader may have stored and left between the read above and this
        // lock; its put precedes its guard's drop, so this sees the body.
        if let Some(body) = get(project_id, ns, db, sql) {
            return Flight::Hit(body);
        }
        match reg.get(&k) {
            None => {
                let notify = Arc::new(Notify::new());
                reg.insert(k.clone(), notify.clone());
                return Flight::Lead(LeadGuard { key: k, notify });
            }
            Some(n) => n.clone(),
        }
    };
    // Enable the waiter first, then check the flight is still ours: a leader's
    // drop removes the entry before `notify_waiters`, so either it ran before
    // `enable` (entry gone or replaced here, no wait) or after (we are woken).
    let notified = notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    let still_ours = inflight()
        .lock()
        .get(&k)
        .is_some_and(|n| Arc::ptr_eq(n, &notify));
    if !still_ours {
        return after_wait(project_id, ns, db, sql);
    }
    // No cap of its own: the leader's guard drops when its handler future does
    // (done, failed, panicked, client gone, or the router's request timeout),
    // and that always wakes us. A shorter cap restarted a slow query from
    // scratch beside the leader's, past the request timeout for every follower.
    notified.await;
    after_wait(project_id, ns, db, sql)
}

fn after_wait(project_id: Uuid, ns: &'static str, db: &str, sql: &str) -> Flight {
    match get(project_id, ns, db, sql) {
        Some(body) => Flight::Hit(body),
        None => Flight::Run,
    }
}

/// Test-only: insert with an explicit TTL by backdating the timestamp.
#[cfg(test)]
pub fn put_with_ttl(
    project_id: Uuid,
    ns: &'static str,
    db: &str,
    sql: &str,
    body: Bytes,
    ttl: Duration,
) {
    let at = Instant::now() - (DEFAULT_TTL - ttl);
    cache().lock().put(key(project_id, ns, db, sql), (at, body));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use uuid::Uuid;

    #[test]
    fn put_then_get_hits_within_ttl() {
        let p = Uuid::new_v4();
        put(p, "query", "db1", "select 1", Bytes::from_static(b"BODY"));
        let got = get(p, "query", "db1", "select 1");
        assert_eq!(got.as_deref(), Some(&b"BODY"[..]));
    }

    #[test]
    fn miss_on_different_project_or_sql_or_db() {
        let p = Uuid::new_v4();
        put(p, "query", "db1", "select 1", Bytes::from_static(b"X"));
        assert!(
            get(Uuid::new_v4(), "query", "db1", "select 1").is_none(),
            "different project must miss"
        );
        assert!(
            get(p, "query", "db1", "select 2").is_none(),
            "different sql must miss"
        );
        assert!(
            get(p, "query", "db2", "select 1").is_none(),
            "different db must miss"
        );
    }

    #[test]
    fn expires_after_ttl() {
        let p = Uuid::new_v4();
        put_with_ttl(
            p,
            "query",
            "db1",
            "q",
            Bytes::from_static(b"Y"),
            Duration::from_millis(0),
        );
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            get(p, "query", "db1", "q").is_none(),
            "expired entry must miss"
        );
    }

    #[test]
    fn namespace_separates_query_and_semantic() {
        let p = Uuid::new_v4();
        put(p, "query", "", "SPEC", Bytes::from_static(b"Q"));
        put(p, "semantic", "", "SPEC", Bytes::from_static(b"S"));
        assert_eq!(get(p, "query", "", "SPEC").as_deref(), Some(&b"Q"[..]));
        assert_eq!(get(p, "semantic", "", "SPEC").as_deref(), Some(&b"S"[..]));

        // The typed vs `untyped` split relies on this too: `/query` writes under
        // "query", `?untyped` under "query-untyped", so the same SQL on the same
        // project can't cross-read the other's cell types (see `oxy-api-custom-apps`' `data_plane/query.rs`).
        put(p, "query-untyped", "", "SPEC", Bytes::from_static(b"U"));
        assert_eq!(
            get(p, "query", "", "SPEC").as_deref(),
            Some(&b"Q"[..]),
            "an untyped entry must not clobber the typed one"
        );
        assert_eq!(
            get(p, "query-untyped", "", "SPEC").as_deref(),
            Some(&b"U"[..])
        );
    }

    /// A pinned staging request's entry never answers live, and live's never
    /// answers staging: the partition from [`scope_for`] is part of the key.
    #[test]
    fn staging_and_live_partitions_never_cross_read() {
        let p = Uuid::new_v4();
        let pin = Uuid::new_v4();
        put(
            p,
            "semantic",
            &scope_for(Some(pin)),
            "SPEC",
            Bytes::from_static(b"STAGING"),
        );
        assert!(
            get(p, "semantic", &scope_for(None), "SPEC").is_none(),
            "live must not be served a staging answer"
        );
        put(
            p,
            "semantic",
            &scope_for(None),
            "SPEC",
            Bytes::from_static(b"LIVE"),
        );
        assert_eq!(
            get(p, "semantic", &scope_for(Some(pin)), "SPEC").as_deref(),
            Some(&b"STAGING"[..]),
            "staging keeps its own entry"
        );
    }

    /// Followers holding the flight's `Notify`: every holder but the registry
    /// entry and the leader's guard.
    fn waiters(p: Uuid, ns: &'static str, db: &str, sql: &str) -> usize {
        inflight()
            .lock()
            .get(&key(p, ns, db, sql))
            .map_or(0, |n| Arc::strong_count(n).saturating_sub(2))
    }

    async fn lead(p: Uuid, sql: &str) -> LeadGuard {
        match begin(p, "query", "db", sql).await {
            Flight::Lead(g) => g,
            _ => panic!("expected to lead"),
        }
    }

    #[tokio::test]
    async fn concurrent_callers_get_one_leader_and_its_body() {
        let p = Uuid::new_v4();
        let guard = lead(p, "q").await;
        let followers: Vec<_> = (0..8)
            .map(|_| tokio::spawn(async move { begin(p, "query", "db", "q").await }))
            .collect();
        // Every follower is parked on the leader (or will see its body).
        while waiters(p, "query", "db", "q") < followers.len() {
            tokio::task::yield_now().await;
        }
        put(p, "query", "db", "q", Bytes::from_static(b"LEADER"));
        drop(guard);
        for f in followers {
            match f.await.unwrap() {
                Flight::Hit(b) => assert_eq!(&b[..], b"LEADER"),
                _ => panic!("follower must be served the leader's body"),
            }
        }
        assert_eq!(waiters(p, "query", "db", "q"), 0);
    }

    #[tokio::test]
    async fn leader_dropped_without_storing_tells_follower_to_run() {
        let p = Uuid::new_v4();
        let guard = lead(p, "q").await;
        let follower = tokio::spawn(async move { begin(p, "query", "db", "q").await });
        while waiters(p, "query", "db", "q") < 1 {
            tokio::task::yield_now().await;
        }
        drop(guard);
        assert!(matches!(follower.await.unwrap(), Flight::Run));
        // The flight is over: the next caller leads again.
        let _again = lead(p, "q").await;
    }

    #[tokio::test]
    async fn other_project_never_joins_a_flight() {
        let p = Uuid::new_v4();
        let _guard = lead(p, "q").await;
        let other = tokio::time::timeout(
            Duration::from_secs(5),
            begin(Uuid::new_v4(), "query", "db", "q"),
        )
        .await
        .expect("a different project must not wait on this flight");
        assert!(matches!(other, Flight::Lead(_)));
    }
}
