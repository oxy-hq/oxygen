//! Process-level background jobs that the agentic runtime needs to
//! keep healthy.
//!
//! Three responsibilities, deliberately co-located in a single task so
//! we don't accumulate background slots over time:
//!
//! 1. **Reaper.** Periodically calls
//!    [`crate::crud::reap_stale_tasks`] to free tasks
//!    claimed by workers that died without cleanup (OOM, panic,
//!    network partition, hung kernel). Without this, a single dead
//!    worker permanently strands every task it held until the next
//!    server restart triggers
//!    [`crate::transport::DurableTransport::run_reaper`]
//!    as a one-shot pre-pass — which is what the system *used* to
//!    rely on exclusively, and which silently lost work between
//!    restarts.
//!
//! 2. **Matcher health probe.** Periodically fires a self-NOTIFY on
//!    [`crate::router::HEALTH_PROBE_CHANNEL`] so every listener (on
//!    this instance and any peer) can observe that the LISTEN/NOTIFY
//!    pipeline is end-to-end functional. Catches the failure mode
//!    where the connection looks healthy (keepalive succeeds) but
//!    server-side notification delivery has stalled. The router
//!    records `last_probe_received_at` on every receipt and bumps the
//!    process-wide [`crate::router::PROBES_RECEIVED`] /
//!    [`crate::router::LAST_PROBE_RECEIVED_MILLIS`],
//!    which the worker's `/metrics` endpoint exports as
//!    `oxy_router_last_probe_received_timestamp_seconds`. Alerting is a
//!    staleness expression on that gauge in VictoriaMetrics. It used to
//!    be absence-detection over an `info` log line, which cost O(peers
//!    squared) lines per interval and landed in a store that carries no
//!    alerts — see `PROBES_RECEIVED` for the measurements.
//!
//! 3. **Retention.** Hourly: old terminal queue rows, then what the staff
//!    console's tables would otherwise keep for ever (task history, expired
//!    pauses, rows of workers long gone).
//!
//! 4. **Worker registry beat.** Every 15s a process that drives queue work
//!    refreshes its row in `agentic_workers` ([`crate::crud::workers`]), and
//!    stamps it stopped when this loop is cancelled. A view for operators,
//!    never a gate: see that module.
//!
//! 5. **Availability probe.** Every 5s, one round trip to the database, from
//!    a task of its own (the loop's jobs wait on the pool while the database
//!    is away). A process that sees an outage end reports it, and every
//!    claim's silence is counted from that moment: see
//!    [`crate::crud::availability`].
//!
//! ## Why one task, not three
//!
//! All cadences are slow (reaper ~30s, probe ~60s) and none are
//! latency-sensitive. Splitting them into separate tokio tasks would
//! buy nothing and add extra `CancellationToken`s to pass around at
//! shutdown. A single `select!` loop with a couple of tickers is
//! simpler to reason about and stop cleanly.

use std::sync::Arc;
use std::time::Duration;

use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

use crate::crud;
use agentic_core::task_router::TaskRouter;

/// How often the reaper scans `agentic_task_queue` for stale claims.
///
/// 30s is the recovery RTO — a worker that dies takes at most one
/// `visibility_timeout_secs` (60s default) + one reaper interval
/// before its tasks reappear as `queued`. Total worst case: ~90s
/// from worker death to another worker picking up the dropped task.
/// Tightening to 5s would shave that to ~65s at the cost of 6× more
/// queries; not worth it for the failure mode (worker crashes are
/// rare in steady state).
pub const REAPER_INTERVAL: Duration = Duration::from_secs(30);

/// How often we self-NOTIFY on the matcher health-probe channel.
///
/// 60s is the alert resolution: monitors typically alarm on three
/// missed probes (~3 min of silence), which is short enough to catch
/// a stuck listener in time to bounce the pod, long enough that a
/// minute-long blip during failover doesn't page anyone.
pub const HEALTH_PROBE_INTERVAL: Duration = Duration::from_secs(60);

/// How often a process refreshes its row in the worker registry.
pub const WORKER_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(crud::WORKER_HEARTBEAT_SECS);

/// What this process tells the worker registry about itself. Its id is not
/// here: it is the one its claims carry (`transport::process_worker_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetMember {
    /// The fleet role (`worker`, `serve`, `ide`, `all`).
    pub role: String,
    pub version: String,
    pub commit_sha: Option<String>,
    /// The process's in-flight cap for queue-claimed work.
    pub max_inflight: i32,
    /// `true` for a process whose job is the queue (`oxy worker`): it
    /// registers at once, so an idle fleet is visible. `false` for a process
    /// that only sometimes drives queue work (`oxy serve`): it registers once
    /// it has first claimed something, and until then mints no worker id, so
    /// its shutdown still skips the claim release a process without one has
    /// no use for (`process_worker_id_if_initialized`).
    pub registers_idle: bool,
}

impl FleetMember {
    /// This process's registry row, or `None` while it has none to write.
    fn registration(&self) -> Option<crud::WorkerRegistration> {
        let worker_id = if self.registers_idle {
            crate::transport::process_worker_id()
        } else {
            crate::transport::process_worker_id_if_initialized()?
        };
        Some(crud::WorkerRegistration {
            worker_id: worker_id.to_string(),
            role: self.role.clone(),
            host: crud::host_of_worker_id(worker_id).to_string(),
            version: self.version.clone(),
            commit_sha: self.commit_sha.clone(),
            max_inflight: self.max_inflight,
        })
    }
}

/// Tunables for [`start_with_options`]. Production uses [`Default`];
/// tests shrink the intervals so probe / reap behaviour can be
/// exercised inside a fast suite.
#[derive(Debug, Clone)]
pub struct BackgroundJobsOptions {
    pub reaper_interval: Duration,
    pub health_probe_interval: Duration,
    pub worker_heartbeat_interval: Duration,
    /// How often this process checks that it can reach the database
    /// (`crud::availability`).
    pub availability_probe_interval: Duration,
    /// `None` keeps this process out of the worker registry (tests, and any
    /// host that has not said what it is).
    pub member: Option<FleetMember>,
}

impl Default for BackgroundJobsOptions {
    fn default() -> Self {
        Self {
            reaper_interval: REAPER_INTERVAL,
            health_probe_interval: HEALTH_PROBE_INTERVAL,
            worker_heartbeat_interval: WORKER_HEARTBEAT_INTERVAL,
            availability_probe_interval: crud::availability::PROBE_INTERVAL,
            member: None,
        }
    }
}

/// How often the retention prune scans `agentic_task_queue` for old terminal
/// rows. Hourly — pruning is housekeeping, not latency-sensitive like the
/// reaper.
pub const RETENTION_INTERVAL: Duration = Duration::from_secs(3600);
/// Default age after which `completed`/`cancelled` rows are deleted.
pub const DEFAULT_COMPLETED_RETENTION: Duration = Duration::from_secs(7 * 24 * 3600);
/// Default age after which `failed`/`dead` rows are deleted — longer, because
/// they're the dead-letter triage surface.
pub const DEFAULT_DEAD_RETENTION: Duration = Duration::from_secs(30 * 24 * 3600);

const RETENTION_INTERVAL_ENV: &str = "OXY_TASK_QUEUE_RETENTION_INTERVAL_SECS";
const COMPLETED_RETENTION_ENV: &str = "OXY_TASK_QUEUE_RETENTION_DAYS";
const DEAD_RETENTION_ENV: &str = "OXY_TASK_QUEUE_DEAD_RETENTION_DAYS";

/// Operator-tunable retention for the internal-jobs queue. A `None` window
/// means "keep that class forever" (set the env var to `0`/`off`); both `None`
/// disables the prune loop entirely.
#[derive(Debug, Clone)]
pub struct RetentionConfig {
    pub interval: Duration,
    pub completed_ttl: Option<Duration>,
    pub dead_ttl: Option<Duration>,
}

impl Default for RetentionConfig {
    fn default() -> Self {
        Self {
            interval: RETENTION_INTERVAL,
            completed_ttl: Some(DEFAULT_COMPLETED_RETENTION),
            dead_ttl: Some(DEFAULT_DEAD_RETENTION),
        }
    }
}

impl RetentionConfig {
    /// Read retention settings from the environment, falling back to
    /// [`Default`]. `OXY_TASK_QUEUE_RETENTION_DAYS` /
    /// `OXY_TASK_QUEUE_DEAD_RETENTION_DAYS` accept a day count, or `0`/`off` to
    /// keep that class forever; `OXY_TASK_QUEUE_RETENTION_INTERVAL_SECS`
    /// (min 60) sets the sweep cadence.
    pub fn from_env() -> Self {
        let d = Self::default();
        Self {
            interval: std::env::var(RETENTION_INTERVAL_ENV)
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .filter(|&n| n >= 60)
                .map(Duration::from_secs)
                .unwrap_or(d.interval),
            completed_ttl: ttl_days_from_env(COMPLETED_RETENTION_ENV, d.completed_ttl),
            dead_ttl: ttl_days_from_env(DEAD_RETENTION_ENV, d.dead_ttl),
        }
    }

    /// True when at least one class is being pruned.
    pub fn enabled(&self) -> bool {
        self.completed_ttl.is_some() || self.dead_ttl.is_some()
    }
}

/// Parse a `<env>=<days>` retention window. `0` / `off` / `never` → `None`
/// (keep forever); unset or unparseable → `default`.
fn ttl_days_from_env(var: &str, default: Option<Duration>) -> Option<Duration> {
    match std::env::var(var) {
        Ok(raw) => {
            let v = raw.trim().to_lowercase();
            if v == "0" || v == "off" || v == "never" {
                return None;
            }
            v.parse::<u64>()
                .ok()
                .filter(|&n| n > 0)
                .map(|days| Duration::from_secs(days * 24 * 3600))
                .or(default)
        }
        Err(_) => default,
    }
}

/// Spawn the process-level background jobs.
///
/// Call this once at app startup, after migrations have run. Holds
/// the returned [`CancellationToken`] for the lifetime of the
/// process; cancel it on shutdown to stop the loop cleanly.
/// A reaper dead letter ends its run through `dead_letter`, whose observers
/// are told of each root run it fails. `member` is what this process tells
/// the worker registry about itself.
pub fn start(
    db: DatabaseConnection,
    router: Arc<dyn TaskRouter>,
    dead_letter: crud::DeadLetterPorts,
    member: FleetMember,
) -> CancellationToken {
    let options = BackgroundJobsOptions {
        member: Some(member),
        ..BackgroundJobsOptions::default()
    };
    start_with_options(db, router, options, dead_letter)
}

/// Like [`start`] but with configurable intervals. Test-facing.
pub fn start_with_options(
    db: DatabaseConnection,
    router: Arc<dyn TaskRouter>,
    options: BackgroundJobsOptions,
    dead_letter: crud::DeadLetterPorts,
) -> CancellationToken {
    let cancel = CancellationToken::new();
    let task_cancel = cancel.clone();

    tracing::info!(
        target: "background",
        reaper_interval_secs = options.reaper_interval.as_secs(),
        health_probe_interval_secs = options.health_probe_interval.as_secs(),
        "background jobs started: reaper + health probe + retention + worker registry"
    );

    spawn_availability_watch(
        db.clone(),
        options.availability_probe_interval,
        cancel.clone(),
    );

    tokio::spawn(async move {
        let mut reaper_tick = tokio::time::interval(options.reaper_interval);
        // `Skip` semantics: if the loop falls behind, don't fire
        // queued ticks back-to-back. A reaper is liveness-driven, not
        // count-driven.
        reaper_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let mut probe_tick = tokio::time::interval(options.health_probe_interval);
        // Same `Skip` semantics + drain the always-immediate first
        // tick. The probe's value is "X seconds since last seen", so
        // an at-startup probe is misleading (no listeners on peer
        // instances might be up yet anyway). Let one interval elapse
        // before the first emission so the signal is meaningful.
        probe_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        probe_tick.tick().await;

        // Retention prune. Always scheduled: with both queue classes kept
        // for ever (`RetentionConfig::enabled` false) the queue prune deletes
        // nothing, and the operator tables are then bounded by this sweep
        // alone. Drain the immediate first tick so we don't sweep during the
        // startup storm.
        let retention = RetentionConfig::from_env();
        let mut retention_tick = tokio::time::interval(retention.interval);
        retention_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        retention_tick.tick().await;

        // The registry beat. Its first tick is immediate, so a worker shows
        // up as soon as it boots; `Skip`, because a beat says "alive now" and
        // two in a row say nothing more.
        let member = options.member;
        let mut worker_tick = tokio::time::interval(options.worker_heartbeat_interval);
        worker_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = task_cancel.cancelled() => {
                    tracing::debug!(target: "background", "background jobs cancelled");
                    mark_stopped(&db, member.as_ref()).await;
                    return;
                }
                // Parked for ever in a process that is no fleet member.
                _ = worker_tick.tick(), if member.is_some() => {
                    beat(&db, member.as_ref()).await;
                }
                _ = reaper_tick.tick() => {
                    run_reaper_cycle(&db, &dead_letter).await;
                }
                _ = probe_tick.tick() => {
                    router.emit_health_probe().await;
                }
                _ = retention_tick.tick() => {
                    run_retention_cycle(&db, &retention).await;
                }
            }
        }
    });

    cancel
}

/// The availability probe, as a task of its own.
///
/// Not an arm of the loop above. Every job there waits on the pool, for up to
/// its acquire timeout while the database is away, and a probe that waits its
/// turn behind one of them is not taken: as an arm, a 25 s stop of Postgres
/// under a running server went unreported.
fn spawn_availability_watch(db: DatabaseConnection, interval: Duration, cancel: CancellationToken) {
    tokio::spawn(async move {
        let mut watch = crud::availability::AvailabilityWatch::default();
        let mut tick = tokio::time::interval(interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tick.tick() => watch_availability(&db, &mut watch).await,
            }
        }
    });
}

/// One availability probe, and the report when it ends an outage.
///
/// The report gives every claim in the fleet its visibility timeout again, so
/// it is logged as a warning: it is the one line that says why nothing was
/// reaped for a minute after a failover.
async fn watch_availability(
    db: &DatabaseConnection,
    watch: &mut crud::availability::AvailabilityWatch,
) {
    use crud::availability::{PROBE_TIMEOUT, Verdict, mark_recovered, probe};

    let reachable = matches!(
        tokio::time::timeout(PROBE_TIMEOUT, probe(db)).await,
        Ok(Ok(()))
    );
    let Verdict::Recovered { down_for } = watch.observe(reachable, std::time::Instant::now())
    else {
        return;
    };
    // A report that does not land leaves the recovery pending: the database
    // is not back, and the next probe tries again.
    if matches!(
        tokio::time::timeout(PROBE_TIMEOUT, mark_recovered(db)).await,
        Ok(Ok(()))
    ) {
        watch.reported();
        tracing::warn!(
            target: "background",
            down_for_secs = down_for.as_secs(),
            "the database is reachable again; every claim's silence counts from now"
        );
    }
}

/// How long a clean exit waits to record itself. The database may be the
/// thing that is going away (Ctrl-C on a dev box stops both at once), and a
/// row left without `stopped_at` only reads as lost, 45 seconds later.
const MARK_STOPPED_TIMEOUT: Duration = Duration::from_secs(2);

/// One registry beat. A failure is a debug line, not a warning: the next beat
/// is 15 seconds away, and a database that refuses this write is already
/// failing louder things.
async fn beat(db: &DatabaseConnection, member: Option<&FleetMember>) {
    let Some(registration) = member.and_then(FleetMember::registration) else {
        return;
    };
    if let Err(e) = crud::heartbeat_worker(db, &registration).await {
        tracing::debug!(target: "background", error = %e, "worker registry beat failed");
    }
}

/// Record this process's clean exit, if it ever registered.
async fn mark_stopped(db: &DatabaseConnection, member: Option<&FleetMember>) {
    let Some(registration) = member.and_then(FleetMember::registration) else {
        return;
    };
    let stop = crud::mark_worker_stopped(db, &registration.worker_id);
    match tokio::time::timeout(MARK_STOPPED_TIMEOUT, stop).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            tracing::debug!(target: "background", error = %e, "worker registry stop not recorded");
        }
        Err(_) => {
            tracing::debug!(target: "background", "worker registry stop timed out");
        }
    }
}

/// One reaper pass, as its own root span.
///
/// The span is the point: this loop runs on `oxy-worker`, which had **zero**
/// trace-correlated log lines (`internal-docs/2026-09-09-hyperdx-observability-findings.md`
/// §3) because every line it emits comes from a background loop that is
/// outside any span. A `warn!` with no trace id is a line you can only grep;
/// inside a span it is a trace you can open, with the cycle's duration and
/// outcome already on it. The outcome fields are recorded even on the quiet
/// path — the log stays gated on `total() > 0`, but "the reaper ran and found
/// nothing" is exactly the fact you want when asking why a task sat unclaimed.
#[tracing::instrument(
    target = "background",
    name = "reaper_cycle",
    skip_all,
    fields(requeued = tracing::field::Empty, dead_lettered = tracing::field::Empty)
)]
async fn run_reaper_cycle(db: &DatabaseConnection, dead_letter: &crud::DeadLetterPorts) {
    match crud::reap_stale_tasks(db, dead_letter).await {
        Ok(outcome) => {
            // `TASKS_REQUEUED` / `TASKS_DEAD_LETTERED` are incremented inside
            // `reap_stale_tasks` itself (see `crud::queue`), not
            // here — this is only one of four call sites that reach it.
            // Logging stays gated on `total() > 0` so the 30s loop doesn't
            // flood with "reaper cycle: 0 0" on the happy path.
            let span = tracing::Span::current();
            span.record("requeued", outcome.requeued);
            span.record("dead_lettered", outcome.dead_lettered);
            if outcome.total() > 0 {
                tracing::info!(
                    target: "background",
                    requeued = outcome.requeued,
                    dead_lettered = outcome.dead_lettered,
                    "reaper cycle: reclaimed stale tasks"
                );
            }
        }
        Err(e) => {
            tracing::warn!(
                target: "background",
                error = %e,
                "reaper cycle failed; will retry on next interval"
            );
        }
    }
}

/// One retention pass, as its own root span. Same reasoning as
/// [`run_reaper_cycle`]: an hourly prune that fails silently is invisible
/// without a span to hang the failure on.
#[tracing::instrument(
    target = "background",
    name = "retention_cycle",
    skip_all,
    fields(pruned = tracing::field::Empty)
)]
async fn run_retention_cycle(db: &DatabaseConnection, cfg: &RetentionConfig) {
    match crud::purge_old_terminal_tasks(db, cfg.completed_ttl, cfg.dead_ttl).await {
        Ok(0) => {
            // Quiet on the happy path.
            tracing::Span::current().record("pruned", 0u64);
        }
        Ok(n) => {
            tracing::Span::current().record("pruned", n);
            tracing::info!(
                target: "background",
                count = n,
                "retention cycle: pruned old terminal task-queue rows"
            );
        }
        Err(e) => {
            tracing::warn!(
                target: "background",
                error = %e,
                "retention cycle failed; will retry on next interval"
            );
        }
    }
    prune_operator_tables(db).await;
}

/// The staff console's tables, bounded: task history past its window, pauses
/// long expired, workers long gone. Each is independent of the others and of
/// the queue prune above, so one failing does not skip the rest.
async fn prune_operator_tables(db: &DatabaseConnection) {
    let sweeps = [
        (
            "task history",
            crud::purge_old_transitions(db, crud::TRANSITION_RETENTION).await,
        ),
        ("expired pauses", crud::purge_expired_pauses(db).await),
        ("stopped workers", crud::purge_old_workers(db).await),
    ];
    for (what, result) in sweeps {
        match result {
            Ok(0) => {}
            Ok(count) => {
                tracing::info!(target: "background", what, count, "retention cycle: pruned");
            }
            Err(e) => {
                tracing::warn!(target: "background", what, error = %e,
                    "retention cycle: prune failed; will retry on next interval");
            }
        }
    }
}

#[cfg(test)]
mod retention_tests {
    use super::{RetentionConfig, ttl_days_from_env};
    use std::time::Duration;

    #[test]
    fn default_prunes_both_classes() {
        let cfg = RetentionConfig::default();
        assert!(cfg.enabled());
        assert_eq!(cfg.completed_ttl, Some(Duration::from_secs(7 * 24 * 3600)));
        assert_eq!(cfg.dead_ttl, Some(Duration::from_secs(30 * 24 * 3600)));
    }

    #[test]
    fn ttl_days_parses_off_switches_to_none() {
        let var = "OXY_TEST_TTL_OFF";
        let default = Some(Duration::from_secs(99));
        for off in ["0", "off", "never", " OFF "] {
            unsafe { std::env::set_var(var, off) };
            assert_eq!(
                ttl_days_from_env(var, default),
                None,
                "{off} should disable"
            );
        }
        unsafe { std::env::remove_var(var) };
    }

    #[test]
    fn ttl_days_parses_day_count() {
        let var = "OXY_TEST_TTL_DAYS";
        unsafe { std::env::set_var(var, "3") };
        assert_eq!(
            ttl_days_from_env(var, None),
            Some(Duration::from_secs(3 * 24 * 3600))
        );
        unsafe { std::env::remove_var(var) };
    }

    #[test]
    fn ttl_days_unset_uses_default() {
        assert_eq!(
            ttl_days_from_env("OXY_TEST_TTL_UNSET_XYZ", Some(Duration::from_secs(42))),
            Some(Duration::from_secs(42))
        );
    }

    #[test]
    fn disabled_when_both_none() {
        let cfg = RetentionConfig {
            interval: Duration::from_secs(3600),
            completed_ttl: None,
            dead_ttl: None,
        };
        assert!(!cfg.enabled());
    }
}
