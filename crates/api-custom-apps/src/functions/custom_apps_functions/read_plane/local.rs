//! This process's result cache: the lookup a route call makes before it runs
//! ([`begin`]), the store after it ran ([`put`]), and the two ways a write
//! reaches it ([`apply`], [`reset`]).
//!
//! One lock over three pieces: the stored results (`cache`), the generations
//! a store is checked against and the leaders in flight (`flight`). Every
//! operation holds it for a map lookup or a scan of one project's entries,
//! never across an await.
//!
//! **Serving needs a listener.** A result is answered from here only while
//! this process hears every invalidation (rule 13): the fan-out marks its
//! listener attached with [`set_listener_attached`], and until it does
//! [`serving_allowed`] is false and a route call in `serve` mode is treated
//! as `observe`. Attaching starts from an empty cache, since what was stored
//! while nobody listened may have missed a write.
//!
//! **A new build waits.** A run of a build this process first saw less than
//! the fan-out gate's settle time ago is not stored ([`build_settled`],
//! `settle`).
//!
//! **So does a flag change.** Writes are announced only for an org whose
//! `fn_read_plane` is on, so what was stored before the flag changed may
//! have missed one: the first call after this process takes another state
//! of the flag finds the cache empty, and nothing is stored until every
//! process has taken it ([`flag_settled`]). Any org's change counts; the
//! flag rarely moves.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use oxy_shared::read_plane::Invalidation;
use parking_lot::Mutex;
use uuid::Uuid;

use super::cache::{MAX_BODY_BYTES, MAX_BYTES, Slot, Store};
use super::flight::{self, Generations, InFlight, Leading, Snapshot};
use super::key::{FnCacheEntry, FnCacheKey};
use super::settle::Settling;

/// The longest a caller waits for the leader of its key before running
/// itself.
const FOLLOW_WAIT: Duration = Duration::from_secs(30);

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

/// The right to store one result under one key, held from [`begin`] (or
/// [`lead`]) to [`put`]. Dropped without a `put`, it stores nothing, and the
/// callers waiting on it run themselves.
#[derive(Debug)]
pub struct LeadGuard {
    key: FnCacheKey,
    since: Snapshot,
    /// Set when callers of the key wait on this one.
    leading: Option<Leading>,
}

impl LeadGuard {
    /// The key this guard may store under.
    pub fn key(&self) -> &FnCacheKey {
        &self.key
    }
}

impl Drop for LeadGuard {
    fn drop(&mut self) {
        if let Some(leading) = &self.leading {
            plane().in_flight.finish(&self.key, leading.id);
        }
        // The `Leading` sender drops with the guard, after the marker is gone:
        // a follower woken by it finds either the stored result or no leader.
    }
}

struct Plane {
    store: Store,
    generations: Generations,
    in_flight: InFlight,
    settling: Settling,
    /// The `fn_read_plane` flag's last change in this process, as the plane
    /// last followed it.
    flag_changed: Option<Instant>,
}

impl Plane {
    fn new() -> Self {
        Self {
            store: Store::new(MAX_BYTES),
            generations: Generations::default(),
            in_flight: InFlight::default(),
            settling: Settling::default(),
            flag_changed: None,
        }
    }

    /// Empty the plane if the flag changed since it last looked.
    fn follow_flag(&mut self, changed: Option<Instant>) {
        if self.flag_changed != changed {
            self.flag_changed = changed;
            self.clear();
        }
    }

    /// Drop every stored result and refuse every run in flight its store.
    fn clear(&mut self) {
        self.generations.reset();
        self.store.clear();
        self.in_flight.clear();
        publish_size(&self.store);
    }
}

static PLANE: LazyLock<Mutex<Plane>> = LazyLock::new(|| Mutex::new(Plane::new()));

static LISTENER_ATTACHED: AtomicBool = AtomicBool::new(false);

/// The plane, emptied first when the flag changed since it last looked.
fn plane() -> parking_lot::MutexGuard<'static, Plane> {
    let mut p = PLANE.lock();
    p.follow_flag(flag_changed());
    p
}

fn flag_changed() -> Option<Instant> {
    oxy_feature_flags::cache::changed_at(oxy_feature_flags::FN_READ_PLANE)
}

fn publish_size(store: &Store) {
    let (entries, bytes) = store.size();
    oxy_telemetry::metrics::sources::set_read_plane_cache(entries, bytes);
}

/// Look `k` up: a stored result is a [`Flight::Hit`]; with none, the first
/// caller leads and the rest wait for it (at most 30 s), then take what it
/// stored or run themselves.
pub async fn begin(k: &FnCacheKey) -> Flight {
    let follow = {
        let mut p = plane();
        if let Some(entry) = p.store.hit(k, Instant::now()) {
            return Flight::Hit(entry);
        }
        let since = p.generations.snapshot();
        match p.in_flight.follow_or_lead(k) {
            Ok(follow) => follow,
            Err(leading) => {
                return Flight::Lead(LeadGuard {
                    key: k.clone(),
                    since,
                    leading: Some(leading),
                });
            }
        }
    };
    let _ = tokio::time::timeout(FOLLOW_WAIT, flight::leader_done(follow)).await;
    match plane().store.hit(k, Instant::now()) {
        Some(entry) => Flight::Hit(entry),
        None => Flight::Run,
    }
}

/// A stored result that answers `k`, without leading or waiting: what a
/// call that will store nothing looks up.
pub fn hit(k: &FnCacheKey) -> Option<Arc<FnCacheEntry>> {
    plane().store.hit(k, Instant::now())
}

/// The right to store under `k` without looking it up or waiting: a
/// `?refresh` call, and an observe-mode run, which always runs.
pub fn lead(k: &FnCacheKey) -> LeadGuard {
    LeadGuard {
        key: k.clone(),
        since: plane().generations.snapshot(),
        leading: None,
    }
}

/// What is stored under `k`, body or not, without waiting for a leader: what
/// observe mode compares a fresh run with.
pub fn peek(k: &FnCacheKey) -> Option<Arc<FnCacheEntry>> {
    plane()
        .store
        .get(k, Instant::now())
        .map(|slot| slot.entry.clone())
}

/// Store `e` under the guard's key, unless a relation it read was written
/// since [`begin`] (or [`lead`]), or it is not a result that may be kept:
/// not 2xx, 1 MiB or larger, or uncacheable.
pub fn put(g: LeadGuard, e: FnCacheEntry) {
    store(g, e, true);
}

/// [`put`] for observe mode: the etag and read set are kept, the body is not.
pub fn put_etag(g: LeadGuard, e: FnCacheEntry) {
    store(g, e, false);
}

/// Whether `e` may be kept at all (rule 15).
pub fn storable(e: &FnCacheEntry) -> bool {
    (200..300).contains(&e.http_status)
        && e.body.len() < MAX_BODY_BYTES
        && e.read_set.uncacheable.is_none()
}

fn store(g: LeadGuard, e: FnCacheEntry, body_kept: bool) -> bool {
    if !storable(&e) {
        return false;
    }
    let stored = {
        let mut p = plane();
        let raced = p
            .generations
            .moved_since(g.key.project_id, g.since, &e.read_set);
        if !raced {
            let slot = Slot::new(&g.key, e, body_kept);
            p.store.insert(g.key.clone(), slot);
            publish_size(&p.store);
        }
        !raced
    };
    // The guard drops here, after the lock is released: its drop takes it.
    drop(g);
    stored
}

/// Drop every stored result `i` invalidates, and log it so a run that began
/// before it cannot store; answers how many were dropped.
pub fn apply(i: &Invalidation) -> usize {
    let dropped = {
        let mut p = plane();
        p.generations.record(i);
        let dropped = p.store.drop_invalidated(i);
        publish_size(&p.store);
        dropped
    };
    oxy_telemetry::metrics::record::read_plane_invalidation(&i.source, scope_code(i));
    dropped
}

fn scope_code(i: &Invalidation) -> &'static str {
    use oxy_shared::read_plane::Scope;
    match i.scope {
        Scope::Relations(_) => "relations",
        Scope::Project => "project",
        Scope::Lake { .. } => "lake",
    }
}

/// Drop every stored result: an invalidation may have been missed. A run in
/// flight cannot store what it read before.
pub fn reset() {
    plane().clear();
}

/// Whether a run of `build_id` beginning now may store its result: only once
/// this process has known the build for the fan-out gate's settle time
/// (`read_plane_notify::GATE_SETTLE`), so that every write after the run began is
/// announced. Notes the build as seen.
pub fn build_settled(build_id: Uuid) -> bool {
    plane().settling.settled(build_id, Instant::now())
}

/// Whether a run beginning now may store its result as far as the
/// `fn_read_plane` flag goes: once its last change in this process is a flag
/// refresh and the gate's settle time old, so every process has taken it
/// and announces what it should. Never before the flags are loaded.
pub fn flag_settled() -> bool {
    let refresh = oxy_feature_flags::cache::refresh_every();
    super::settle::flag_settled(flag_changed(), Instant::now(), refresh)
}

/// Whether a result may be answered from this process's cache: only while
/// the fan-out's listener hears every invalidation.
pub fn serving_allowed() -> bool {
    LISTENER_ATTACHED.load(Ordering::Acquire)
}

/// The fan-out says whether its listener is attached. Attaching after a
/// detach (or for the first time) empties the cache first, so nothing stored
/// while nobody listened is ever answered.
pub fn set_listener_attached(attached: bool) {
    if attached && !LISTENER_ATTACHED.load(Ordering::Acquire) {
        reset();
    }
    LISTENER_ATTACHED.store(attached, Ordering::Release);
}

#[cfg(test)]
#[path = "local_tests.rs"]
mod tests;
