//! Fleet jobs: work whose answer is global rather than per replica, which every
//! process that runs singleton work starts and each claims per interval in
//! `fleet_job_claims` (`oxy-server`'s `drivers/fleet_jobs.rs`), so the fleet
//! runs it once per interval. Filled through
//! [`SurfaceSeams::fleet_jobs`](super::SurfaceSeams::fleet_jobs).

use sea_orm::DatabaseConnection;
use tokio_util::sync::CancellationToken;

/// What a fleet job is started from.
pub struct FleetJobDeps<'a> {
    pub db: &'a DatabaseConnection,
    /// Cancelled when the process shuts down.
    pub shutdown: &'a CancellationToken,
}

/// One fleet job an extracted surface hands in. The job claims its own work
/// through the fleet claim (`oxy_host_dispatch::fleet_claim`), so starting it on several replicas
/// at once is safe — that is the contract a job takes on by being one.
#[derive(Clone, Copy)]
pub struct FleetJobSeam {
    /// Names the job in the startup check and the boot log.
    pub name: &'static str,
    /// Starts the job. Spawns and returns; nothing waits on it at shutdown.
    pub start: fn(&FleetJobDeps<'_>),
}

/// The fleet jobs the custom-app surface must hand in. A worker without them
/// would boot, and the storage figures the staff console shows would stop
/// moving with nothing failing.
pub const CUSTOM_APP_FLEET_JOBS: [&str; 13] = [
    "custom_app_asset_lifecycle_verify",
    "custom_app_storage_sweeper",
    "custom_app_usage_backfill_sweep",
    // Without it, a published event a crash left in an org's outbox is never
    // relayed, and a stale outbox is never reported.
    "custom_app_event_relay_sweep",
    // Without it, a dead task never reaches its delivery, and events and
    // schema revisions are never pruned.
    "custom_app_event_retention",
    // Without it, a pipeline's or a rollup's change to a watched table never
    // reaches its listeners (a host write's nudge is the fast path only), and
    // the event log mirror is never written.
    "custom_app_table_watch_sweep",
    // Without it, a captured write whose nudge was lost or debounced away is
    // never shipped to Airhouse, and a stale change stream is never reported.
    "oltp_changes_relay_sweep",
    // Without it, a store whose writes no nudge announced is never drained.
    "oltp_changes_weekly_sweep",
    // Without it, a default catalog app never reaches a new org, and an install
    // whose store an operator provisioned never gets its tables.
    "catalog_installs_sweep",
    // Without it, a pipeline's or a rollup's write to the lake reaches no
    // function result cache: a cached result stays stale to its `maxAgeSeconds`.
    "custom_app_read_plane_lake_sweep",
    // Without it, mail sent to an app's address is never read off the queue,
    // and held mail past its 30 days is never deleted.
    "custom_app_mail_in_reader",
    // Without it, session recordings outlive their 30 days: on a dev box the
    // filesystem fallback has nothing else that expires them.
    "custom_app_replay_sweeper",
    // Without it, no digest of an app's sessions is written unless an admin
    // asks for one, and the rows a person's recording delete masked stay on
    // disk until their part merges or its day is dropped.
    "custom_app_insights_digest_sweep",
];

/// Refuse a fleet-job list that lacks one [`CUSTOM_APP_FLEET_JOBS`] names, or
/// names one twice.
pub fn require_fleet_jobs(jobs: &[FleetJobSeam]) -> Result<(), String> {
    let mut seen = std::collections::HashSet::new();
    for j in jobs {
        if !seen.insert(j.name) {
            return Err(format!("fleet job `{}` is registered twice", j.name));
        }
    }
    let missing: Vec<&str> = CUSTOM_APP_FLEET_JOBS
        .iter()
        .copied()
        .filter(|n| !seen.contains(n))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the surface seams start none of the fleet job(s) {missing:?}; on a split fleet \
             nothing else runs them"
        ))
    }
}
