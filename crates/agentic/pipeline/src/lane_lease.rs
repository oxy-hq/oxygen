//! Taking a run's driver lease, within its lane's limit.
//!
//! Every loop that drives a run off the queue takes the run's driver lease
//! first (`recovery::recover_single_run`), and this is that step. A lane an
//! operator has capped (`oxy_airconductor::crud::lanes`) admits a run only
//! while it is under its limits, and the check and the lease happen in one
//! transaction under the lane's advisory lock, so two processes cannot both
//! take the last place. A lane with no limit takes the lease exactly as
//! before, with no transaction and no lock.
//!
//! [`admit`] is the cheaper half, applied to a whole selection before any
//! per-run work: it drops what a snapshot says has no room. It can be wrong in
//! both directions for a moment (another process took the place, or freed
//! one), which is why the lease checks again.
//!
//! **A limit that cannot be read is no limit.** A read of the limits table
//! that fails leaves the run to be leased as it was before limits existed. The
//! other choice wedges the whole queue behind one failing statement, or behind
//! a binary that started before its migration ran. Once a limit *is* known,
//! any failure of the lock or the count holds the run for the next tick: it
//! is never driven past a limit this process has read.

use agentic_core::airconductor::StuckRun;
use agentic_core::lane::{LaneLimit, LaneMap, LaneRoom};
use agentic_runtime::entity::run;
use oxy_airconductor::crud::lanes;
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};

/// What became of a request for a run's driver lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lease {
    /// This process drives the run.
    Acquired,
    /// Another live driver has it.
    HeldByLiveDriver,
    /// The run's lane, or its workspace's share of it, is full. The run is
    /// untouched (`driver_id IS NULL`), so the next selection that finds room
    /// takes it.
    NoRoom,
}

/// Drop from `pending` the runs whose lane has no room, by a snapshot.
///
/// Returns the runs to drive, in the order to drive them. The runs left out
/// stay queued and unleased.
pub(crate) async fn admit(
    db: &DatabaseConnection,
    pending: Vec<StuckRun>,
    lanes: &LaneMap,
) -> Vec<StuckRun> {
    let mut room = match lanes::lane_room(db, lanes).await {
        Ok(room) => room,
        Err(e) => {
            tracing::warn!(target: "recovery", error = %e, "lane limits could not be read; selecting without them");
            LaneRoom::unlimited()
        }
    };
    let (taken, left) = room.admit(pending, lanes);
    if !left.is_empty() {
        tracing::debug!(
            target: "recovery",
            count = left.len(),
            "leaving runs queued: their lane is at its limit"
        );
    }
    taken
}

/// Take the driver lease on `root` for `driver_id`, if its lane has room.
///
/// `Err` is a failure of the lease write itself, which the callers treat as
/// they always have.
pub(crate) async fn lease_run(
    db: &DatabaseConnection,
    root: &run::Model,
    driver_id: &str,
    lanes: &LaneMap,
) -> Result<Lease, String> {
    let lane = lanes.lane_of(root.source_type.as_deref());
    let limit = match lanes::lane_limit(db, lane).await {
        Ok(limit) => limit,
        Err(e) => {
            tracing::warn!(target: "recovery", run_id = %root.id, lane, error = %e, "lane limit could not be read; leasing without it");
            None
        }
    };
    let lease = match limit {
        None => lease_of(agentic_runtime::crud::try_acquire_driver(db, &root.id, driver_id).await)?,
        Some(limit) => lease_within(db, root, driver_id, (lanes, lane, limit)).await?,
    };
    match lease {
        Lease::Acquired => cleared_for_resume(db, &root.id).await,
        Lease::HeldByLiveDriver => tracing::info!(
            target: "recovery",
            run_id = %root.id,
            "skipping recovery: a live driver already holds the lease"
        ),
        Lease::NoRoom => tracing::debug!(
            target: "recovery",
            run_id = %root.id,
            lane,
            "not leased: the run's lane is at its limit"
        ),
    }
    Ok(lease)
}

fn lease_of(acquired: Result<bool, DbErr>) -> Result<Lease, String> {
    match acquired {
        Ok(true) => Ok(Lease::Acquired),
        Ok(false) => Ok(Lease::HeldByLiveDriver),
        Err(e) => Err(format!("driver lease acquire failed: {e}")),
    }
}

/// The lease under a limit: lock the lane, count, lease, commit.
async fn lease_within(
    db: &DatabaseConnection,
    root: &run::Model,
    driver_id: &str,
    (lanes, lane, limit): (&LaneMap, &str, LaneLimit),
) -> Result<Lease, String> {
    let txn = match db.begin().await {
        Ok(txn) => txn,
        Err(e) => return Ok(held(root, lane, "could not open a transaction", &e)),
    };
    match lanes::try_lock_lane(&txn, lane).await {
        Ok(true) => {}
        // Another process is admitting to this lane right now.
        Ok(false) => return Ok(Lease::NoRoom),
        Err(e) => return Ok(held(root, lane, "could not lock the lane", &e)),
    }
    let (in_lane, in_workspace) =
        match lanes::lane_in_flight(&txn, lanes, lane, root.workspace_id, &root.id).await {
            Ok(counts) => counts,
            Err(e) => return Ok(held(root, lane, "could not count the lane", &e)),
        };
    if !limit.admits(in_lane, in_workspace) {
        return Ok(Lease::NoRoom);
    }
    let lease =
        lease_of(agentic_runtime::crud::try_acquire_driver(&txn, &root.id, driver_id).await)?;
    match txn.commit().await {
        Ok(()) => Ok(lease),
        // Whether the lease landed is unknown. If it did, nobody heartbeats
        // it, so it lapses and the run is selected again.
        Err(e) => Ok(held(root, lane, "could not commit the lease", &e)),
    }
}

fn held(root: &run::Model, lane: &str, what: &'static str, error: &DbErr) -> Lease {
    tracing::warn!(
        target: "recovery",
        run_id = %root.id,
        lane,
        error = %error,
        "{what}; leaving the run for the next tick"
    );
    Lease::NoRoom
}

/// This process now owns the run: clear any stale "server restarted: run will
/// be resumed automatically" note `cleanup_stale_runs` left behind (or any
/// other earlier error), so the UI does not keep a red "Pipeline error" banner
/// over a run that is being resumed. Best-effort: a failure leaves the stale
/// note in place and does not block the resume.
async fn cleared_for_resume(db: &DatabaseConnection, run_id: &str) {
    if let Err(e) = agentic_runtime::crud::clear_run_error(db, run_id).await {
        tracing::warn!(
            target: "recovery",
            run_id = %run_id,
            error = %e,
            "failed to clear stale error_message on recovery claim"
        );
    }
}
