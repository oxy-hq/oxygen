//! The fleet sweep: every [`SWEEP_INTERVAL`] one replica, holding the
//! [`SWEEP_JOB`] claim, queues a relay for every due mark and logs the ones
//! waiting past [`STALE_AFTER`]. Reads the platform database only.

use agentic_core::task_queue::TaskQueue;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::task_queue::DataQueue;

use super::{
    SETTLE, STALE_AFTER, SWEEP_INTERVAL, SWEEP_JOB, drained, enqueue_relay, is_relayed, marks,
};

/// One sweep: queue a relay for every due mark ([`marks::due`]) of an org
/// with `app_events` on that was published more than [`SETTLE`] ago, and log
/// `app_events_outbox_stale` for every due mark whose work has waited more
/// than [`STALE_AFTER`] — published lately or not, so neither continuous
/// publishing nor a relay failing on every pass hides it. Every environment
/// whose store is relayed is swept: production's, staging's and each
/// sandbox's (Task 17); a mark for a name that is no environment is passed by.
/// Reads the platform database only: it never connects to an org's store.
/// A mark that cannot be queued is logged and skipped; one whose org has no
/// app is marked drained, since nothing in its outbox could be stored.
///
/// **No backfill for marks from before the branch stores were relayed** (R28
/// left staging and sandbox publishes marked but never relayed): there are
/// none to speak of, since a publish is refused while the org's `app_events`
/// flag is off, and it stayed off for every org until relaying the branch
/// stores shipped. One that did exist is due at once, its relay finds nothing
/// waiting (or relays what is), and the mark drains on that first pass.
///
/// A completed sweep publishes the outbox's health gauges
/// (`oxy_app_events_*`, `oxy_telemetry::metrics::sources`): the longest wait
/// and the stale count of the marks it went through.
pub async fn sweep_once(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
) -> Result<SweepReport, DbErr> {
    let mut report = SweepReport::default();
    let mut seen = oxy_telemetry::metrics::sources::SweepHealth::default();
    for due in marks::due(db, SETTLE, STALE_AFTER).await? {
        let (org_id, environment) = (due.org_id, due.environment.as_str());
        if !is_relayed(environment)
            || !oxy_custom_apps_data::events::enabled_for(oxy_feature_flags::port(), org_id)
        {
            continue;
        }
        seen.saw(due.waited, due.waited > STALE_AFTER);
        if due.waited > STALE_AFTER {
            tracing::error!(%org_id, environment, waited_seconds = due.waited.as_secs(), "app_events_outbox_stale");
            report.stale.push(org_id);
        }
        if !due.settled {
            // Its publish's own nudge has queued a relay.
            continue;
        }
        match enqueue_relay(db, queue, org_id, environment).await {
            Ok(true) => report.queued += 1,
            Ok(false) => match marks::platform_now(db).await {
                Ok(now) => drained(db, org_id, environment, now).await,
                Err(e) => {
                    tracing::warn!(%org_id, error = %e, "app events sweep could not read the time")
                }
            },
            Err(e) => {
                tracing::warn!(%org_id, environment, error = %e, "app events sweep could not queue a relay");
            }
        }
    }
    oxy_telemetry::metrics::sources::publish_app_events_sweep(seen);
    Ok(report)
}

/// What one [`sweep_once`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Relays it found or queued waiting.
    pub queued: usize,
    /// The orgs it logged `app_events_outbox_stale` for.
    pub stale: Vec<Uuid>,
}

/// Run [`sweep_once`] once per [`SWEEP_INTERVAL`] across the fleet until
/// shutdown. Every replica that runs singleton work starts it; the
/// [`fleet_claim`](oxy_host_dispatch::fleet_claim) row lets one of them sweep per
/// interval.
pub fn spawn_sweep(db: DatabaseConnection, queue: DataQueue, shutdown: CancellationToken) {
    let pass_db = db.clone();
    tokio::spawn(oxy_host_dispatch::fleet_claim::run_claimed(
        db,
        SWEEP_JOB,
        SWEEP_INTERVAL,
        shutdown.cancelled_owned(),
        move || {
            let db = pass_db.clone();
            let queue = queue.clone();
            async move {
                if let Err(e) = sweep_once(&db, queue.as_ref()).await {
                    tracing::warn!(error = %e, "app events relay sweep failed");
                }
            }
        },
    ));
}
