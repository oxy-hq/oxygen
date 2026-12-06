//! Process-local numbers that owners publish and the observable instruments read.
//!
//! An observable gauge needs its value *pulled* at collection time, which means
//! the callback has to reach whatever owns the number. The owners here are in
//! other crates — the V8 isolate count in
//! `oxy-app` — and a callback registry that let them hand in closures would
//! need `'static` closures holding those owners alive for the process lifetime.
//!
//! Plain atomics avoid all of it. The owner `store`s on the cadence it already
//! has (the pool monitor already wakes every `POOL_HEALTH_INTERVAL`; the isolate
//! count changes on spawn and exit), the callback `load`s. No registry, no
//! lifetimes, no lock on the collection path.
//!
//! **Every value here is per-process**, which is the same caveat
//! `worker_metrics` documents at length for its reap counters: a fleet of N
//! replicas reports N series, and a dashboard that sums them is answering a
//! different question than one that takes `max`. The per-metric guidance lives
//! with each gauge in [`super::instruments`].
//!
//! Absent-vs-zero: these are all deliberately *zero* rather than absent before
//! anything publishes, because zero is the truth for every one of them — no
//! pool yet means no connections, no isolate yet means none live. That is the
//! opposite of the `oxy_router_last_probe_received_timestamp_seconds` case,
//! where zero would read as 1970. Keep the distinction when adding to this list.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The Postgres pool's gauge values. Their owner is the kernel's
/// `oxy_shared::db_pool_metrics`, so the pool monitor (`oxy-platform`) can
/// publish them without depending on this crate; re-exported here for the
/// observable callbacks in [`super::instruments`].
pub use oxy_shared::db_pool_metrics::{
    DB_POOL_IDLE, DB_POOL_MAX, DB_POOL_SIZE, DB_POOL_STARVATION_EVENTS, DB_POOL_STARVED,
    set_db_pool, set_db_pool_starved,
};

/// V8 isolates alive in this process right now.
///
/// One invocation is one isolate on one OS thread, so this is simultaneously
/// the isolate count, the function concurrency and the count of threads
/// outside Tokio's pool. **Nothing bounds it today** — there is no semaphore in
/// `custom_apps_functions/`, and the `cpu: 2` limit sizes Tokio's workers, not
/// these. This gauge is the measurement that has to exist before a cap can be
/// sized, and its high-water mark across the fleet is the input to both the
/// concurrency limit and the per-isolate heap ceiling (the two only make sense
/// together: heap ceiling × concurrency cap ≤ the pod's memory budget).
pub static ISOLATES_LIVE: AtomicI64 = AtomicI64::new(0);

/// High-water mark of [`ISOLATES_LIVE`] since process start.
///
/// A gauge scraped every 30s misses a spike that opens and closes between two
/// scrapes, and the spike is exactly what the cap has to be sized against. This
/// never decreases, so `max` over the fleet is the number to size from.
pub static ISOLATES_LIVE_PEAK: AtomicI64 = AtomicI64::new(0);

/// Raise [`ISOLATES_LIVE`] and keep [`ISOLATES_LIVE_PEAK`] up to date.
pub fn isolate_started() {
    let live = ISOLATES_LIVE.fetch_add(1, Ordering::Relaxed) + 1;
    // Compare-and-swap rather than a plain store: two threads starting at once
    // would otherwise let the lower of the two win and understate the peak.
    let mut peak = ISOLATES_LIVE_PEAK.load(Ordering::Relaxed);
    while live > peak {
        match ISOLATES_LIVE_PEAK.compare_exchange_weak(
            peak,
            live,
            Ordering::Relaxed,
            Ordering::Relaxed,
        ) {
            Ok(_) => break,
            Err(observed) => peak = observed,
        }
    }
}

/// Lower [`ISOLATES_LIVE`]. Pairs with [`isolate_started`].
pub fn isolate_finished() {
    ISOLATES_LIVE.fetch_sub(1, Ordering::Relaxed);
}

/// Isolate threads detached after their termination grace period expired.
///
/// The home of the count that `oxy-app`'s
/// `custom_apps_functions::runtime::abandoned_isolates()` reads. It lives here
/// rather than in that module so the value is reachable from the metrics layer
/// on **every** role — the counter was previously a private static that only
/// `worker_metrics` read, so it was exported by `oxy worker` alone. The worker
/// does create isolates (it claims scheduled and job-mode `app_function`
/// tasks), but **route-mode** invocations run on `oxy serve`, which exported
/// nothing — so the majority of them were uncounted.
pub static ISOLATES_ABANDONED: AtomicU64 = AtomicU64::new(0);

/// Count one abandoned isolate thread.
pub fn isolate_abandoned() -> u64 {
    ISOLATES_ABANDONED.fetch_add(1, Ordering::Relaxed) + 1
}

/// Threads abandoned so far on this process. Healthy is zero.
pub fn abandoned_isolates() -> u64 {
    ISOLATES_ABANDONED.load(Ordering::Relaxed)
}

/// Raises [`ISOLATES_LIVE`] for as long as it is held.
///
/// An RAII pair rather than two bare calls, because the isolate thread has
/// several exit paths — an early `return` when its Tokio runtime fails to
/// build, a panic inside tenant code, and the normal end — and a missed
/// decrement is a gauge that drifts upward forever.
///
/// **An abandoned thread keeps its guard**, so it keeps counting as live. That
/// is correct rather than a leak in the accounting: a detached isolate is still
/// holding a thread and a heap, and the number this gauge exists to inform — how
/// much memory concurrent isolates can demand — has to include it.
pub struct IsolateGuard(());

impl IsolateGuard {
    /// Count one isolate as live until the returned guard drops.
    pub fn enter() -> Self {
        isolate_started();
        Self(())
    }
}

impl Drop for IsolateGuard {
    fn drop(&mut self) {
        isolate_finished();
    }
}

/// Admission permits currently held by running invocations.
///
/// The numerator of the saturation ratio for the function concurrency cap.
/// Distinct from [`ISOLATES_LIVE`] and the gap between them is informative: a
/// permit is released when the invocation returns, but an **abandoned** isolate
/// keeps its thread and heap without holding a permit. `live > in_use` is
/// therefore the count of isolates the cap is no longer accounting for, which
/// is exactly the leak `ISOLATES_ABANDONED` counts.
pub static ADMISSION_IN_USE: AtomicI64 = AtomicI64::new(0);

/// The configured global permit ceiling, published so the saturation ratio
/// needs no out-of-band constant. Zero means the cap is disabled.
pub static ADMISSION_LIMIT: AtomicI64 = AtomicI64::new(0);

/// Bytes the custom-app bundle cache currently holds.
///
/// The cache was bounded by entry *count* only, which set its ceiling from
/// what tenants publish rather than from anything we chose — 8192 slots × a
/// multi-MiB chunk is GiBs, with the pod's cgroup limit as the only backstop.
/// It is now byte-bounded, and this is what says whether the budget is being
/// approached, together with [`BUNDLE_CACHE_LIMIT`] as its denominator.
pub static BUNDLE_CACHE_BYTES: AtomicU64 = AtomicU64::new(0);

/// The configured resident-byte budget; `0` when the byte bound is disabled.
///
/// **Published at boot, by `custom_apps_bundle_cache::resolve_budget()` from
/// serve startup — not lazily.** The distinction is the whole value of the
/// gauge: left to be resolved by the first custom-app asset request, this reads
/// `0` until then, and `0` is also what "the bound is disabled" looks like. Over
/// that window the two are indistinguishable and the saturation ratio this is
/// the denominator of divides by zero.
///
/// Same rule as [`set_admission_limit`], for the same reason, and this one
/// reintroduced the defect once before it was caught in review.
pub static BUNDLE_CACHE_LIMIT: AtomicU64 = AtomicU64::new(0);

/// Publish the bundle cache's current resident size.
pub fn set_bundle_cache_bytes(bytes: u64) {
    BUNDLE_CACHE_BYTES.store(bytes, Ordering::Relaxed);
}

/// Publish the bundle cache's configured budget.
pub fn set_bundle_cache_limit(bytes: u64) {
    BUNDLE_CACHE_LIMIT.store(bytes, Ordering::Relaxed);
}

/// Results the Oxy Function read plane's in-process cache holds.
pub static READ_PLANE_ENTRIES: AtomicU64 = AtomicU64::new(0);

/// Result bytes the read plane's in-process cache holds.
pub static READ_PLANE_BYTES: AtomicU64 = AtomicU64::new(0);

/// Publish the read plane's cache size, after every change to it.
pub fn set_read_plane_cache(entries: u64, bytes: u64) {
    READ_PLANE_ENTRIES.store(entries, Ordering::Relaxed);
    READ_PLANE_BYTES.store(bytes, Ordering::Relaxed);
}

/// Publish the admission cap's ceiling once it is known.
///
/// **Call this at boot, not lazily.** Published only as a side effect of the
/// first invocation, this gauge reads `0` — the documented value for "the cap
/// is disabled" — for the whole window between a replica starting and its first
/// function call, which on most replicas is not short. The saturation ratio it
/// is the denominator of would divide by zero over exactly that window.
pub fn set_admission_limit(limit: i64) {
    ADMISSION_LIMIT.store(limit, Ordering::Relaxed);
}

/// Invocations waiting for a concurrency permit right now.
///
/// The semaphore bounds how many invocations *run*; this is how many are
/// parked. It matters because a waiter is not free: admission happens inside
/// `runtime::run`, after the function bundle, the invocation context and the
/// resolved host have been moved in, so each waiter retains all of that for up
/// to the queue budget. Under saturation that is `arrival_rate × budget` live
/// bundles, eating the same headroom the concurrency arithmetic is spending —
/// while `admission.in_use` and `isolates.live` both read perfectly healthy.
///
/// Without this series that state is invisible until it is an outage.
pub static ADMISSION_QUEUED: AtomicI64 = AtomicI64::new(0);

/// Raises [`ADMISSION_QUEUED`] for as long as it is held.
pub struct QueueGuard(());

impl QueueGuard {
    /// Count one invocation as queued until the returned guard drops.
    pub fn enter() -> Self {
        ADMISSION_QUEUED.fetch_add(1, Ordering::Relaxed);
        Self(())
    }

    /// How many are queued right now, for a ceiling check.
    pub fn depth() -> i64 {
        ADMISSION_QUEUED.load(Ordering::Relaxed)
    }
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        ADMISSION_QUEUED.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Raises [`ADMISSION_IN_USE`] for as long as it is held.
///
/// Separate from [`IsolateGuard`] on purpose. This one covers the whole
/// invocation — including the setup before an isolate exists and the teardown
/// after it is gone — because that is the window a permit is actually occupied
/// for. Conflating the two would understate saturation by however long setup
/// takes.
pub struct AdmissionGuard(());

impl AdmissionGuard {
    /// Count one permit as held until the returned guard drops.
    pub fn enter() -> Self {
        ADMISSION_IN_USE.fetch_add(1, Ordering::Relaxed);
        Self(())
    }
}

impl Drop for AdmissionGuard {
    fn drop(&mut self) {
        ADMISSION_IN_USE.fetch_sub(1, Ordering::Relaxed);
    }
}

// ── Relay health ────────────────────────────────────────────────────────────
//
// The OLTP change stream relay and the app events relay are queued by sweeps
// (`oltp_changes::relay::sweep`, `app_events::relay::sweep_once`) that run as
// fleet jobs: every replica that runs singleton work starts the loop, and the
// `fleet_job_claims` row lets **one** of them sweep per interval. So these are
// per-process in a sharper sense than the rest of this file: on any scrape only
// the replica that swept last holds current values, every other replica holds
// zeros (it never swept) or **whatever it saw when it last held the claim**,
// which can be arbitrarily old once the claim moves. An alert takes `max`
// across replicas, and keeps only the series of a replica that swept lately:
// `max(oxy_oltp_changes_stale_orgs and on(pod)
//   (time() - oxy_oltp_changes_sweep_last_run_timestamp_seconds < 60))`.
// The last-run gauge alone, `time() - max(...)`, is the "is the sweep running
// at all" alert. Zero before any sweep, which does read as 1970: the `max`
// over replicas is what makes that harmless, since the claiming replica's is
// real.

/// Unix seconds when this process last completed an OLTP change stream sweep.
pub static OLTP_CHANGES_SWEEP_LAST_RUN: AtomicU64 = AtomicU64::new(0);
/// The longest a production mark the last sweep found due and waiting had
/// waited (`now - pending_since`), in seconds; 0 when none was.
pub static OLTP_CHANGES_OLDEST_WAIT: AtomicU64 = AtomicU64::new(0);
/// Production marks the last sweep judged stale: waiting past
/// `marks::stale_bound` of their interval, the ones `oltp_changes_stale` is
/// logged for (counted whether or not the backoff rate limit let the line out).
pub static OLTP_CHANGES_STALE_ORGS: AtomicU64 = AtomicU64::new(0);
/// Production marks backed off after a failed pass: `failures > 0` and
/// `retry_after` still ahead, as of the last sweep.
pub static OLTP_CHANGES_FAILING_ORGS: AtomicU64 = AtomicU64::new(0);
/// Production rows of `oltp_change_holds` (a table, or a writer's whole
/// stream, the relay stopped shipping), as of the last sweep.
pub static OLTP_CHANGES_HELD_TABLES: AtomicU64 = AtomicU64::new(0);

/// Unix seconds when this process last completed an app events relay sweep.
pub static APP_EVENTS_SWEEP_LAST_RUN: AtomicU64 = AtomicU64::new(0);
/// The longest an outbox mark the last sweep found due had waited, in
/// seconds, across every relayed environment; 0 when none was due.
pub static APP_EVENTS_OUTBOX_OLDEST_WAIT: AtomicU64 = AtomicU64::new(0);
/// Outbox marks the last sweep logged `app_events_outbox_stale` for.
pub static APP_EVENTS_OUTBOX_STALE_ORGS: AtomicU64 = AtomicU64::new(0);

/// What one relay sweep saw of the marks it went through: the longest wait
/// and how many it judged stale. The sweep fills it as it goes, and publishes
/// it once it has finished, so a sweep that fails half way publishes nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepHealth {
    pub oldest_wait: Duration,
    pub stale: u64,
}

impl SweepHealth {
    /// One mark with work waiting `waited`, `stale` or not.
    pub fn saw(&mut self, waited: Duration, stale: bool) {
        self.oldest_wait = self.oldest_wait.max(waited);
        self.stale += u64::from(stale);
    }
}

/// The OLTP change stream's marks and holds beyond those the sweep went
/// through, read once per sweep: a backed-off mark is not due, so the sweep's
/// own loop never sees it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OltpChangesBacklog {
    pub failing_orgs: u64,
    pub held_tables: u64,
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Publish a completed OLTP change stream sweep. `backlog` is `None` when its
/// read failed: the failing and held gauges then keep their last values
/// rather than drop to a zero that would read as healthy.
pub fn publish_oltp_changes_sweep(health: SweepHealth, backlog: Option<OltpChangesBacklog>) {
    OLTP_CHANGES_OLDEST_WAIT.store(health.oldest_wait.as_secs(), Ordering::Relaxed);
    OLTP_CHANGES_STALE_ORGS.store(health.stale, Ordering::Relaxed);
    if let Some(backlog) = backlog {
        OLTP_CHANGES_FAILING_ORGS.store(backlog.failing_orgs, Ordering::Relaxed);
        OLTP_CHANGES_HELD_TABLES.store(backlog.held_tables, Ordering::Relaxed);
    }
    OLTP_CHANGES_SWEEP_LAST_RUN.store(unix_now(), Ordering::Relaxed);
}

/// Publish a completed app events relay sweep.
pub fn publish_app_events_sweep(health: SweepHealth) {
    APP_EVENTS_OUTBOX_OLDEST_WAIT.store(health.oldest_wait.as_secs(), Ordering::Relaxed);
    APP_EVENTS_OUTBOX_STALE_ORGS.store(health.stale, Ordering::Relaxed);
    APP_EVENTS_SWEEP_LAST_RUN.store(unix_now(), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The peak must survive the live count coming back down — it is the only
    /// record of a spike that opened and closed between two scrapes, which is
    /// the case the concurrency cap has to be sized against.
    #[test]
    fn isolate_peak_holds_after_the_live_count_falls() {
        ISOLATES_LIVE.store(0, Ordering::Relaxed);
        ISOLATES_LIVE_PEAK.store(0, Ordering::Relaxed);

        isolate_started();
        isolate_started();
        isolate_started();
        assert_eq!(ISOLATES_LIVE.load(Ordering::Relaxed), 3);
        assert_eq!(ISOLATES_LIVE_PEAK.load(Ordering::Relaxed), 3);

        isolate_finished();
        isolate_finished();
        isolate_finished();
        assert_eq!(ISOLATES_LIVE.load(Ordering::Relaxed), 0);
        assert_eq!(
            ISOLATES_LIVE_PEAK.load(Ordering::Relaxed),
            3,
            "the peak is the whole point of the second static"
        );
    }

    #[test]
    fn a_sweep_health_keeps_the_longest_wait_and_counts_stale_marks() {
        let mut health = SweepHealth::default();
        health.saw(Duration::from_secs(40), false);
        health.saw(Duration::from_secs(700), true);
        health.saw(Duration::from_secs(90), true);
        assert_eq!(
            health,
            SweepHealth {
                oldest_wait: Duration::from_secs(700),
                stale: 2,
            }
        );
    }

    /// A completed sweep publishes every value and its time; a backlog that
    /// could not be read leaves the failing and held gauges where they were.
    #[test]
    fn a_published_sweep_sets_its_gauges() {
        let before = unix_now();
        OLTP_CHANGES_FAILING_ORGS.store(5, Ordering::Relaxed);
        let health = SweepHealth {
            oldest_wait: Duration::from_secs(612),
            stale: 3,
        };
        publish_oltp_changes_sweep(health, None);
        assert_eq!(OLTP_CHANGES_OLDEST_WAIT.load(Ordering::Relaxed), 612);
        assert_eq!(OLTP_CHANGES_STALE_ORGS.load(Ordering::Relaxed), 3);
        assert_eq!(OLTP_CHANGES_FAILING_ORGS.load(Ordering::Relaxed), 5);
        assert!(OLTP_CHANGES_SWEEP_LAST_RUN.load(Ordering::Relaxed) >= before);

        let backlog = OltpChangesBacklog {
            failing_orgs: 1,
            held_tables: 4,
        };
        publish_oltp_changes_sweep(SweepHealth::default(), Some(backlog));
        assert_eq!(OLTP_CHANGES_OLDEST_WAIT.load(Ordering::Relaxed), 0);
        assert_eq!(OLTP_CHANGES_FAILING_ORGS.load(Ordering::Relaxed), 1);
        assert_eq!(OLTP_CHANGES_HELD_TABLES.load(Ordering::Relaxed), 4);

        publish_app_events_sweep(health);
        assert_eq!(APP_EVENTS_OUTBOX_OLDEST_WAIT.load(Ordering::Relaxed), 612);
        assert_eq!(APP_EVENTS_OUTBOX_STALE_ORGS.load(Ordering::Relaxed), 3);
        assert!(APP_EVENTS_SWEEP_LAST_RUN.load(Ordering::Relaxed) >= before);
    }
}
