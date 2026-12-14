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
//! **Bounded by bytes, not only by count** (`Store`). A body is a whole query
//! result, sized by whatever the app asked for, so the entry cap alone left the
//! resident total to the tenants: enough distinct large results on one replica
//! and the pod's memory limit was the only bound, which kills the process for
//! every other app. The total now stays under a budget (64 MiB, or
//! `OXY_RESULT_CACHE_MAX_MB`), least recently used first, and a result over an
//! eighth of it is served without being kept. Single-flight still holds for
//! such a result: the callers already waiting on its flight are handed the
//! leader's body (`InFlight::handoff`), one copy shared between them, and it is
//! freed when the last of them has answered.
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

/// Entry cap, kept beside the byte budget; whichever binds first wins. It
/// bounds the per-entry bookkeeping the byte count leaves out.
const MAX_ENTRIES: usize = 2048;
/// Default freshness window. Short — custom-app dashboards want recent data;
/// this only collapses bursts (re-renders, multiple widgets, fast reloads).
const DEFAULT_TTL: Duration = Duration::from_secs(30);

/// Resident-byte budget when the deployment names none.
///
/// A budget, not a measurement: against the pod's 2 GiB limit it is small
/// enough that this cache cannot be why a replica reaches the ceiling, and at
/// a 30-second TTL it is still thousands of ordinary dashboard results.
///
/// `OXY_RESULT_CACHE_MAX_MB` overrides it, in megabytes. The central config
/// parses that (`oxy_surface_core::config`), and `oxy-server` hands the value
/// in with [`configure_budget_mb`]: this crate's `src/` names nothing of the
/// config module. There is no off switch, because off is the unbounded cache
/// this budget replaced.
const DEFAULT_MAX_BYTES: usize = 64 * 1024 * 1024;

/// The largest entry worth keeping, as a fraction of the budget: the bundle
/// cache's rule (`oxy_api_custom_apps_serve::bundle_cache`). Admitting a bigger
/// one would evict a large share of everyone else's results to hold a body that
/// is itself next to go.
const OVERSIZE_DIVISOR: usize = 8;

type Key = (Uuid, &'static str, String, String);

/// What an entry is charged: its body, and the two strings of its key that
/// the request sizes (the partition and the SQL or spec). The fixed-size rest
/// is what [`MAX_ENTRIES`] bounds.
fn cost(k: &Key, body: &Bytes) -> usize {
    body.len() + k.2.len() + k.3.len()
}

/// The LRU and the bytes it holds, kept together so the total cannot drift
/// from the map: every mutation goes through [`Store::insert`],
/// [`Store::get`] or [`Store::remove`]. The budget is per instance, not read
/// from [`byte_budget`] at each insert, so a test can build a small one.
struct Store {
    lru: LruCache<Key, (Instant, Bytes)>,
    resident: usize,
    budget: usize,
}

impl Store {
    fn with_budget(budget: usize) -> Self {
        Self {
            lru: LruCache::new(NonZeroUsize::new(MAX_ENTRIES).expect("MAX_ENTRIES > 0")),
            resident: 0,
            budget,
        }
    }

    /// The body under `k` if it is younger than `DEFAULT_TTL`. An expired
    /// entry is removed on the way, which gives its bytes back.
    fn get(&mut self, k: &Key) -> Option<Bytes> {
        match self.lru.get(k) {
            Some((at, body)) if at.elapsed() < DEFAULT_TTL => Some(body.clone()),
            Some(_) => {
                self.remove(k);
                None
            }
            None => None,
        }
    }

    fn remove(&mut self, k: &Key) {
        if let Some((_, body)) = self.lru.pop(k) {
            self.resident = self.resident.saturating_sub(cost(k, &body));
        }
    }

    /// Store `body` under `k` as of `at`, evicting least-recently-used entries
    /// until the budget holds. `false` when the entry is over the per-entry
    /// ceiling and was not kept.
    fn insert(&mut self, k: Key, at: Instant, body: Bytes) -> bool {
        let incoming = cost(&k, &body);
        if incoming > self.budget / OVERSIZE_DIVISOR {
            // Not kept, and neither is what it would have replaced: a caller
            // that just recomputed this key (`?refresh`) must not leave the
            // older answer behind to be served for the rest of its TTL.
            self.remove(&k);
            return false;
        }
        // `push`, not `put`: `put` returns only a value it replaced, and at
        // the entry cap evicts another key's without saying so, whose bytes
        // would then never be subtracted. `push` hands back either.
        if let Some((old_key, (_, old_body))) = self.lru.push(k, (at, body)) {
            self.resident = self.resident.saturating_sub(cost(&old_key, &old_body));
        }
        self.resident += incoming;
        while self.resident > self.budget {
            match self.lru.pop_lru() {
                Some((victim, (_, body))) => {
                    self.resident = self.resident.saturating_sub(cost(&victim, &body));
                }
                // Only if the total has drifted from the map. Then it is a
                // wrong number, not a loop under the lock every request takes.
                None => {
                    self.resident = 0;
                    break;
                }
            }
        }
        true
    }
}

/// `megabytes` as a byte budget, or the default for none. `saturating_mul`:
/// any `usize` is accepted, and an overflow would panic in a debug build.
fn budget_from(megabytes: Option<usize>) -> usize {
    megabytes
        .filter(|&mb| mb > 0)
        .map_or(DEFAULT_MAX_BYTES, |mb| mb.saturating_mul(1024 * 1024))
}

static BUDGET: OnceLock<usize> = OnceLock::new();

/// Set the cache's byte budget from the deployment's `OXY_RESULT_CACHE_MAX_MB`
/// (`None` or `0`: the default). Call it at boot, before the first request:
/// the cache is built with the budget in force at its first use and keeps it.
/// The first call wins, and the return says whether this was it.
pub fn configure_budget_mb(megabytes: Option<usize>) -> bool {
    BUDGET.set(budget_from(megabytes)).is_ok()
}

/// The budget in force: what [`configure_budget_mb`] stored, or the default in
/// a process that never called it (a test, a CLI command).
fn byte_budget() -> usize {
    BUDGET.get().copied().unwrap_or(DEFAULT_MAX_BYTES)
}

type Cache = Mutex<Store>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Store::with_budget(byte_budget())))
}

/// One flight: the leader's guard, the registry entry and every follower
/// waiting on it hold this.
struct InFlight {
    notify: Notify,
    /// The leader's body when the cache would not keep it (over the per-entry
    /// ceiling). The followers already waiting take it from here, so a large
    /// result is still computed once for a burst of callers. It lives as long
    /// as the flight's last holder, not for a TTL: a caller that arrives after
    /// the flight leads a new one.
    handoff: Mutex<Option<Bytes>>,
}

type Registry = Mutex<HashMap<Key, Arc<InFlight>>>;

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
    cache().lock().get(&key(project_id, ns, db, sql))
}

/// Cache `body`. A body over the per-entry ceiling (`OVERSIZE_DIVISOR`) is
/// not kept, but the followers waiting on its key's flight are still served
/// it: it is left on the flight for them (`InFlight::handoff`).
pub fn put(project_id: Uuid, ns: &'static str, db: &str, sql: &str, body: Bytes) {
    let bytes = body.len();
    let k = key(project_id, ns, db, sql);
    // The cache's lock is released before the registry's is taken: `begin`
    // takes them the other way round.
    let kept = cache()
        .lock()
        .insert(k.clone(), Instant::now(), body.clone());
    if !kept {
        if let Some(flight) = inflight().lock().get(&k) {
            *flight.handoff.lock() = Some(body);
        }
        // `debug`: bounded by what an app actually queries, and the line an
        // operator needs when one widget's result never warms.
        tracing::debug!(
            target: "oxy.custom_app.result_cache",
            project_id = %project_id,
            ns,
            bytes,
            "result exceeds the per-entry cache ceiling; serving without caching"
        );
    }
}

/// Proof that the holder is the one caller computing a key. Dropping it (after
/// [`put`], on an error, a panic, or a cancelled request future) removes the
/// registry entry and wakes every follower.
pub struct LeadGuard {
    key: Key,
    flight: Arc<InFlight>,
}

impl Drop for LeadGuard {
    fn drop(&mut self) {
        inflight().lock().remove(&self.key);
        self.flight.notify.notify_waiters();
    }
}

/// What [`begin`] decided.
pub enum Flight {
    /// A fresh body was cached, or the leader just produced one.
    Hit(Bytes),
    /// Nobody was computing this key: run the query, [`put`] the body, and keep
    /// the guard alive until after the put.
    Lead(LeadGuard),
    /// A leader finished without a body (it failed or was cancelled): run the
    /// query yourself, without leading or waiting again.
    Run,
}

/// Cache read plus single-flight for `(project_id, ns, db, sql)`.
pub async fn begin(project_id: Uuid, ns: &'static str, db: &str, sql: &str) -> Flight {
    if let Some(body) = get(project_id, ns, db, sql) {
        return Flight::Hit(body);
    }
    let k = key(project_id, ns, db, sql);
    let flight = {
        let mut reg = inflight().lock();
        // A leader may have stored and left between the read above and this
        // lock; its put precedes its guard's drop, so this sees the body.
        if let Some(body) = get(project_id, ns, db, sql) {
            return Flight::Hit(body);
        }
        match reg.get(&k) {
            None => {
                let flight = Arc::new(InFlight {
                    notify: Notify::new(),
                    handoff: Mutex::new(None),
                });
                reg.insert(k.clone(), flight.clone());
                return Flight::Lead(LeadGuard { key: k, flight });
            }
            Some(f) => f.clone(),
        }
    };
    // Enable the waiter first, then check the flight is still ours: a leader's
    // drop removes the entry before `notify_waiters`, so either it ran before
    // `enable` (entry gone or replaced here, no wait) or after (we are woken).
    let notified = flight.notify.notified();
    tokio::pin!(notified);
    notified.as_mut().enable();
    let still_ours = inflight()
        .lock()
        .get(&k)
        .is_some_and(|f| Arc::ptr_eq(f, &flight));
    if !still_ours {
        return after_wait(&k, &flight);
    }
    // No cap of its own: the leader's guard drops when its handler future does
    // (done, failed, panicked, client gone, or the router's request timeout),
    // and that always wakes us. A shorter cap restarted a slow query from
    // scratch beside the leader's, past the request timeout for every follower.
    notified.await;
    after_wait(&k, &flight)
}

/// What a follower is served once its flight is over: the cached body, else
/// the one the leader left on the flight because the cache would not keep it,
/// else nothing.
fn after_wait(k: &Key, flight: &InFlight) -> Flight {
    let cached = cache().lock().get(k);
    match cached.or_else(|| flight.handoff.lock().clone()) {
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
    cache()
        .lock()
        .insert(key(project_id, ns, db, sql), at, body);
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

    // The byte budget, on a `Store` of the test's own: the process-wide one
    // takes its budget from the environment once, far too large to fill here.

    fn k(sql: &str) -> Key {
        key(Uuid::nil(), "query", "", sql)
    }

    fn body(len: usize) -> Bytes {
        Bytes::from(vec![0u8; len])
    }

    /// What the map really holds, to compare the running total against.
    fn held(s: &Store) -> usize {
        s.lru.iter().map(|(k, (_, b))| cost(k, b)).sum()
    }

    #[test]
    fn over_budget_evicts_the_least_recently_used_first() {
        // 1,000-byte bodies under two-byte keys: nine fit in 10,000, a tenth
        // does not. Each is under the 1,250-byte ceiling, so all are admitted.
        let mut s = Store::with_budget(10_000);
        let now = Instant::now();
        for i in 0..9 {
            assert!(s.insert(k(&format!("k{i}")), now, body(1_000)));
        }
        assert_eq!(s.lru.len(), 9, "nine fit");
        // A read makes k0 the most recently used, so k1 is the oldest.
        assert!(s.get(&k("k0")).is_some());

        assert!(s.insert(k("k9"), now, body(1_000)));
        assert!(s.get(&k("k1")).is_none(), "the oldest entry goes first");
        assert!(s.get(&k("k0")).is_some(), "a read entry outlives an unread");
        assert!(s.get(&k("k9")).is_some(), "the new entry stays");
        assert_eq!(s.lru.len(), 9);
        assert!(s.resident <= 10_000);
        assert_eq!(s.resident, held(&s));
    }

    /// `LruCache::push` hands back the value it replaced; not subtracting it
    /// would fill the budget with bodies the map no longer holds.
    #[test]
    fn replacing_a_key_does_not_double_count() {
        let mut s = Store::with_budget(100_000);
        let now = Instant::now();
        s.insert(k("q"), now, body(5_000));
        assert_eq!(s.resident, 5_001);
        s.insert(k("q"), now, body(200));
        assert_eq!(s.resident, 201, "the replaced body's bytes are given back");
        s.insert(k("q"), now, body(7_000));
        assert_eq!(s.resident, 7_001);
        assert_eq!(s.lru.len(), 1);
    }

    #[test]
    fn an_oversized_body_is_not_stored_and_evicts_nothing() {
        let mut s = Store::with_budget(8_000);
        let now = Instant::now();
        assert!(s.insert(k("hot"), now, body(100)));
        let before = s.resident;

        assert!(
            !s.insert(k("huge"), now, body(1_001)),
            "over an eighth of the budget"
        );
        assert!(s.get(&k("huge")).is_none());
        assert_eq!(s.resident, before, "a refused body is charged nothing");
        assert!(s.get(&k("hot")).is_some(), "and nothing was evicted for it");

        // The ceiling is `>`: an entry of exactly an eighth is kept.
        assert!(s.insert(k("edge"), now, body(1_000 - "edge".len())));
    }

    /// A refresh that comes back too large to keep must not leave the answer
    /// it was asked to replace in the cache.
    #[test]
    fn an_oversized_replacement_drops_the_entry_it_would_have_replaced() {
        let mut s = Store::with_budget(8_000);
        let now = Instant::now();
        s.insert(k("q"), now, body(100));
        assert!(!s.insert(k("q"), now, body(5_000)));
        assert!(s.get(&k("q")).is_none(), "the older answer is gone");
        assert_eq!(s.resident, 0);
    }

    #[test]
    fn removing_an_expired_entry_gives_its_bytes_back() {
        let mut s = Store::with_budget(100_000);
        let now = Instant::now();
        s.insert(k("fresh"), now, body(300));
        s.insert(k("stale"), now - DEFAULT_TTL, body(4_000));
        assert_eq!(s.resident, 305 + 4_005);

        assert!(s.get(&k("stale")).is_none(), "past its TTL");
        assert_eq!(s.resident, 305, "the expired body no longer counts");
        assert_eq!(s.lru.len(), 1);
        assert!(s.get(&k("fresh")).is_some());
    }

    /// Every size and every kind of step, with the two claims checked after
    /// each: the total is what the map holds, and it is within the budget.
    #[test]
    fn the_total_never_exceeds_the_budget() {
        const BUDGET: usize = 16_000;
        let mut s = Store::with_budget(BUDGET);
        let now = Instant::now();
        for i in 0..2_000usize {
            // 37 keys, so most inserts replace; sizes from 0 to past the ceiling.
            let key = k(&format!("q{}", i % 37));
            match i % 5 {
                0 => {
                    s.get(&key);
                }
                1 => s.remove(&key),
                2 => {
                    s.insert(key, now - DEFAULT_TTL, body(i * 7 % 2_500));
                }
                _ => {
                    s.insert(key, now, body(i * 13 % 2_500));
                }
            }
            assert!(s.resident <= BUDGET, "step {i}: {} resident", s.resident);
            assert_eq!(s.resident, held(&s), "step {i}: the total drifted");
        }
        assert!(s.lru.len() > 1, "the budget held more than one entry");
    }

    /// The entry cap still binds first when bodies are small, and the entry it
    /// evicts is a different key than the one inserted: its bytes must go too.
    #[test]
    fn an_entry_cap_eviction_gives_its_bytes_back() {
        let mut s = Store::with_budget(usize::MAX);
        let now = Instant::now();
        for i in 0..MAX_ENTRIES + 50 {
            s.insert(k(&format!("{i:08}")), now, body(10));
        }
        assert_eq!(s.lru.len(), MAX_ENTRIES);
        assert_eq!(s.resident, MAX_ENTRIES * 18);
    }

    #[test]
    fn the_budget_is_megabytes_and_falls_back_to_the_default() {
        assert_eq!(budget_from(None), DEFAULT_MAX_BYTES);
        assert_eq!(DEFAULT_MAX_BYTES, 64 * 1024 * 1024);
        assert_eq!(budget_from(Some(16)), 16 * 1024 * 1024);
        assert_eq!(budget_from(Some(0)), DEFAULT_MAX_BYTES, "no off switch");
        assert_eq!(budget_from(Some(usize::MAX)), usize::MAX);
    }

    /// Followers holding the flight's `Notify`: every holder but the registry
    /// entry and the leader's guard.
    fn waiters(p: Uuid, ns: &'static str, db: &str, sql: &str) -> usize {
        inflight()
            .lock()
            .get(&key(p, ns, db, sql))
            .map_or(0, |f| Arc::strong_count(f).saturating_sub(2))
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

    /// A result too large to keep is still computed once for a burst: the
    /// followers waiting on the flight are served the leader's body, the one
    /// copy, and nothing of it stays behind for the next caller.
    #[tokio::test]
    async fn an_uncached_body_still_reaches_the_followers_waiting_on_its_flight() {
        let p = Uuid::new_v4();
        let huge = Bytes::from(vec![7u8; byte_budget() / OVERSIZE_DIVISOR + 1]);
        let guard = lead(p, "big").await;
        let followers: Vec<_> = (0..4)
            .map(|_| tokio::spawn(async move { begin(p, "query", "db", "big").await }))
            .collect();
        while waiters(p, "query", "db", "big") < followers.len() {
            tokio::task::yield_now().await;
        }
        put(p, "query", "db", "big", huge.clone());
        assert!(get(p, "query", "db", "big").is_none(), "too large to keep");
        drop(guard);
        for f in followers {
            match f.await.unwrap() {
                Flight::Hit(b) => assert_eq!(
                    b.as_ptr(),
                    huge.as_ptr(),
                    "the leader's own buffer, not a copy of it"
                ),
                _ => panic!("a waiting follower must be served the leader's body"),
            }
        }
        // The flight is over and kept nothing: the next caller leads again.
        let _again = lead(p, "big").await;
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
