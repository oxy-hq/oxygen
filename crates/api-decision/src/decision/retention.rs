//! Decision retention (DE-12): what a finished run keeps, and for how long.
//!
//! | What | Pruned after | Kept whatever its age |
//! | --- | --- | --- |
//! | per-scenario totals (`decision_run_scenario_metrics`) | 30 days ([`DecisionRetentionConfig`]) | a run not finished (resume reads them); the newest done run per reader, mode and environment ([`keep`]) |
//! | Airhouse detail (`oxy_decision.run_detail`) | 90 days | the same, and a run an experiment's design froze its suggestion from |
//! | decision builds | beyond the newest 10 per decision, at each publish ([`builds`]) | every build an environment serves |
//!
//! The run row and its candidates are never pruned: the poll, the list's suggestion,
//! `ctx.math.run` / `latestRun`, comparisons, backtest series and an experiment's link to
//! its run all read them, and they are small. The `agentic_runs` twin of a decision run is
//! deleted by run retention (`OXY_RUN_RETENTION_DAYS`) without harm: only an open run reads
//! it (the cancel flag).
//!
//! A pruned run says so: `metrics_pruned_at` (its search trace answers
//! [`super::search_trace::TraceError::Pruned`]) and `detail_pruned_at` (its detail read
//! answers no rows without asking Airhouse, and `detail_status` reads `unavailable: pruned
//! after N days`). Both prunes are idempotent: a run is marked only once its data is gone.
//!
//! The pruning of totals and detail runs hourly as a fleet job ([`spawn`]); builds are pruned
//! at each publish ([`builds::prune_with_bytes`]).

pub mod builds;
pub mod detail;
mod keep;
pub mod metrics;

use std::time::Duration;

use oxy_surface_core::config::DecisionRetentionConfig;
use sea_orm::DbErr;

/// How much one pass may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Runs considered per statement.
    pub runs: u64,
    /// Scenario-metric rows deleted per statement.
    pub rows: u64,
    /// How long a pass keeps going once it has made progress.
    pub budget: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            runs: 200,
            rows: 50_000,
            budget: Duration::from_secs(60),
        }
    }
}

/// `days` as the SQL window. Zero would be every finished run: the setting maps 0 to "keep
/// everything", so a zero here is a caller's bug, refused rather than obeyed.
fn window(days: u32) -> Result<i32, DbErr> {
    match days {
        0 => Err(DbErr::Custom(
            "decision retention: a 0-day window would prune every finished run".into(),
        )),
        n => i32::try_from(n)
            .map_err(|_| DbErr::Custom(format!("decision retention: {n} days is out of range"))),
    }
}

/// One retention pass over every workspace: scenario metrics, then Airhouse detail, each
/// within `limits` and only where [`DecisionRetentionConfig`] sets a window. Failures are
/// logged; the next pass retries them.
pub async fn pass(
    db: &sea_orm::DatabaseConnection,
    sink: &dyn crate::decision::detail::DetailSink,
    experiments: &dyn oxy_surface_core::decision_ports::DecisionExperiments,
    cfg: DecisionRetentionConfig,
    limits: Limits,
) {
    if let Some(days) = cfg.metrics_days {
        match metrics::prune(db, days, limits).await {
            Ok(p) if p.runs + p.rows > 0 => tracing::info!(
                target: "background", runs = p.runs, rows = p.rows, more = p.more,
                retention_days = days, "decision retention: removed per-scenario totals"),
            Ok(_) => {}
            Err(e) => tracing::warn!(target: "background", error = %e,
                "decision retention: metrics pass failed; retried next pass"),
        }
    }
    if let Some(days) = cfg.detail_days {
        match detail::prune(db, sink, experiments, days, limits).await {
            Ok(p) if p.runs > 0 => tracing::info!(
                target: "background", runs = p.runs, deleted = p.deleted, more = p.more,
                retention_days = days, "decision retention: removed run detail"),
            Ok(_) => {}
            Err(e) => tracing::warn!(target: "background", error = %e,
                "decision retention: detail pass failed; retried next pass"),
        }
    }
}

/// The fleet job's name in `fleet_job_claims`.
pub const JOB: &str = "decision_retention";
/// One pass per interval across the fleet.
pub const INTERVAL: Duration = Duration::from_secs(3600);

/// Start the retention fleet job: [`pass`] once per [`INTERVAL`] across the fleet, until
/// `shutdown`. Every process that runs singleton work starts it; the
/// [`fleet_claim`](oxy_host_dispatch::fleet_claim) row makes it one pass per interval.
/// Returns whether a loop was started: with every window off there is nothing to do.
///
/// A fleet job, not a per-workspace `TaskSpec`: a pass keeps no state (each prune marks a
/// run only once its data is gone, so a pass cut short or failed is simply finished by the
/// next one), and a queue row per workspace per hour would be a durable record of nothing.
/// The Airhouse delete and its marker are one pass: a failed delete leaves the run
/// unmarked, and the next interval retries it.
pub fn spawn(
    db: sea_orm::DatabaseConnection,
    shutdown: tokio_util::sync::CancellationToken,
    sink: std::sync::Arc<dyn crate::decision::detail::DetailSink>,
    experiments: std::sync::Arc<dyn oxy_surface_core::decision_ports::DecisionExperiments>,
    cfg: DecisionRetentionConfig,
) -> bool {
    if cfg.metrics_days.is_none() && cfg.detail_days.is_none() {
        tracing::info!(target: "background",
            "decision retention is off; every run's totals and detail are kept");
        return false;
    }
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        JOB,
        INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let (db, sink, experiments) = (pass_db.clone(), sink.clone(), experiments.clone());
            async move { pass(&db, &*sink, &*experiments, cfg, Limits::default()).await }
        },
    ));
    true
}
