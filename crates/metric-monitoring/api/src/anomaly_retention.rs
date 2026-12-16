//! The fleet job that runs the anomaly retention sweep
//! (`oxy_metric_monitoring::retention`): a closed insight leaves the Insights
//! Inbox once nobody has touched it for `OXY_ANOMALY_RETENTION_DAYS` (90 by
//! default), as a whole event, with its notification ledger row.
//!
//! **Where it runs.** A fleet job ([`JOB`]), claimed once per [`INTERVAL`]
//! across every process that runs singleton work
//! (`oxy_host_dispatch::fleet_claim`), as the inbox's window is
//! (`oxy_api_notifications::inbox_retention`). Were two passes to overlap,
//! each delete is idempotent: a deleted bucket deletes nothing.
//!
//! What it deletes and why is the core's: this module is the schedule.

use std::time::Duration;

use chrono::Utc;
use oxy_metric_monitoring::retention::{SweepStats, sweep_once};
use oxy_surface_core::seams::FleetJobSeam;
use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

/// The `fleet_job_claims` row the sweep claims each interval.
pub const JOB: &str = "metric_anomaly_retention";
/// How often the sweep runs, across the fleet. An insight leaves the inbox
/// within about this long of its window ending.
pub const INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The jobs whose answer is global rather than per replica, for
/// `SurfaceSeams::fleet_jobs`: the anomaly retention sweep, once an hour
/// across the fleet.
pub fn fleet_jobs() -> Vec<FleetJobSeam> {
    vec![FleetJobSeam {
        name: JOB,
        start: |deps| {
            spawn(
                deps.db.clone(),
                deps.shutdown.clone(),
                oxy_surface_core::config::BootConfig::current().anomaly_retention_days,
            );
        },
    }]
}

/// Run the sweep once per [`INTERVAL`] across the fleet until shutdown. Start
/// it on every process that runs singleton work: the claim makes it once per
/// interval.
pub fn spawn(db: DatabaseConnection, shutdown: CancellationToken, retention_days: u32) {
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        JOB,
        INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            async move {
                match sweep_once(&db, Utc::now(), retention_days).await {
                    Ok(SweepStats {
                        events: 0,
                        ledger: 0,
                        ..
                    }) => {}
                    Ok(stats) => tracing::info!(?stats, "metric anomaly retention swept"),
                    Err(e) => tracing::warn!(
                        error = %e,
                        "metric anomaly retention failed; the next interval tries again"
                    ),
                }
            }
        },
    ));
}

#[cfg(test)]
mod tests {
    /// One job, under the name its claim row is keyed by: renaming it would
    /// let a deploy run the old and new names in the same interval.
    #[test]
    fn the_fleet_job_is_the_retention_sweep() {
        let names: Vec<&str> = super::fleet_jobs().iter().map(|j| j.name).collect();
        assert_eq!(names, ["metric_anomaly_retention"]);
    }
}
