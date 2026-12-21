//! Taking a run's driver lease, within its lane's limit and its concurrency
//! group's.
//!
//! Every loop that drives a run off the queue takes the run's driver lease
//! first (`recovery::recover_single_run`), and this is that step. A lane an
//! operator has capped (`oxy_airconductor::crud::lanes`) admits a run only
//! while it is under its limits, and the check and the lease happen in one
//! transaction under the lane's advisory lock, so two processes cannot both
//! take the last place. A run in a concurrency group (an app function's
//! manifest `concurrency`, `oxy_airconductor::crud::groups`) is admitted the
//! same way under its group's lock, taken after the lane's; both are only
//! tried, so there is no wait to deadlock on. A run in no group, in a lane
//! with no limit, takes the lease exactly as before, with no transaction and
//! no lock.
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
//! is never driven past a limit this process has read. The same holds for a
//! group: a run's group that cannot be read is no group, and once it is read a
//! failed lock or count holds the run.

use agentic_core::airconductor::StuckRun;
use agentic_core::concurrency_group::ConcurrencyGroup;
use agentic_core::lane::{LaneLimit, LaneMap};
use agentic_runtime::entity::run;
use oxy_airconductor::crud::{groups, lanes};
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};

/// What became of a request for a run's driver lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lease {
    /// This process drives the run.
    Acquired,
    /// Another live driver has it.
    HeldByLiveDriver,
    /// The run's lane, its workspace's share of it, or its concurrency group
    /// is full. The run is untouched (`driver_id IS NULL`), so the next selection that finds room
    /// takes it.
    NoRoom,
}

/// Drop from `pending` the runs whose lane or concurrency group has no room,
/// by a snapshot.
///
/// Returns the runs to drive, in the order to drive them. The runs left out
/// stay queued and unleased.
pub(crate) async fn admit(
    db: &DatabaseConnection,
    pending: Vec<StuckRun>,
    lanes: &LaneMap,
) -> Vec<StuckRun> {
    let mut room = groups::selection_room(db, lanes, &pending).await;
    let (taken, left) = room.admit(pending, lanes);
    if !left.is_empty() {
        tracing::debug!(
            target: "recovery",
            count = left.len(),
            "leaving runs queued: their lane or concurrency group is at its limit"
        );
    }
    taken
}

/// Take the driver lease on `root` for `driver_id`, if its lane and its
/// concurrency group have room.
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
    let group = match groups::run_group(db, &root.id).await {
        Ok(group) => group,
        Err(e) => {
            tracing::warn!(target: "recovery", run_id = %root.id, error = %e, "concurrency group could not be read; leasing without it");
            None
        }
    };
    let lease = if limit.is_none() && group.is_none() {
        lease_of(agentic_runtime::crud::try_acquire_driver(db, &root.id, driver_id).await)?
    } else {
        let limits = Limits {
            lane: limit.map(|limit| (lanes, lane, limit)),
            group: group.as_ref(),
        };
        lease_within(db, root, driver_id, limits).await?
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
            group = group.as_ref().map(|g| g.key.as_str()),
            "not leased: the run's lane or concurrency group is at its limit"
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

/// What a lease is checked against. At least one is set.
struct Limits<'a> {
    lane: Option<(&'a LaneMap, &'a str, LaneLimit)>,
    group: Option<&'a ConcurrencyGroup>,
}

/// The lease under a limit: lock the lane and count it, lock the group and
/// count it, lease, commit. Locks are taken lane first, group second, and only
/// tried, so no two passes wait on each other.
async fn lease_within(
    db: &DatabaseConnection,
    root: &run::Model,
    driver_id: &str,
    limits: Limits<'_>,
) -> Result<Lease, String> {
    let txn = match db.begin().await {
        Ok(txn) => txn,
        Err(e) => return Ok(held(root, "could not open a transaction", &e)),
    };
    if let Some(lane) = limits.lane
        && let Some(refused) = lane_refuses(&txn, root, lane).await
    {
        return Ok(refused);
    }
    if let Some(group) = limits.group
        && let Some(refused) = group_refuses(&txn, root, group).await
    {
        return Ok(refused);
    }
    let lease =
        lease_of(agentic_runtime::crud::try_acquire_driver(&txn, &root.id, driver_id).await)?;
    match txn.commit().await {
        Ok(()) => Ok(lease),
        // Whether the lease landed is unknown. If it did, nobody heartbeats
        // it, so it lapses and the run is selected again.
        Err(e) => Ok(held(root, "could not commit the lease", &e)),
    }
}

/// `Some(NoRoom)` when the lane's lock is taken or its limit is reached.
async fn lane_refuses(
    txn: &DatabaseTransaction,
    root: &run::Model,
    (lanes, lane, limit): (&LaneMap, &str, LaneLimit),
) -> Option<Lease> {
    match lanes::try_lock_lane(txn, lane).await {
        Ok(true) => {}
        // Another process is admitting to this lane right now.
        Ok(false) => return Some(Lease::NoRoom),
        Err(e) => return Some(held(root, "could not lock the lane", &e)),
    }
    match lanes::lane_in_flight(txn, lanes, lane, root.workspace_id, &root.id).await {
        Ok((in_lane, in_workspace)) => {
            (!limit.admits(in_lane, in_workspace)).then_some(Lease::NoRoom)
        }
        Err(e) => Some(held(root, "could not count the lane", &e)),
    }
}

/// `Some(NoRoom)` when the run is not due yet, or the group's lock is taken,
/// or its places are full.
async fn group_refuses(
    txn: &DatabaseTransaction,
    root: &run::Model,
    group: &ConcurrencyGroup,
) -> Option<Lease> {
    match groups::not_yet_due(txn, &root.id).await {
        Ok(false) => {}
        // Leased now, a delayed run would hold a place for its whole delay.
        Ok(true) => return Some(Lease::NoRoom),
        Err(e) => return Some(held(root, "could not read when the run is due", &e)),
    }
    match groups::try_lock_group(txn, &group.key).await {
        Ok(true) => {}
        // Another process is admitting to this group right now.
        Ok(false) => return Some(Lease::NoRoom),
        Err(e) => return Some(held(root, "could not lock the concurrency group", &e)),
    }
    match groups::group_in_flight(txn, &group.key, &root.id).await {
        Ok(in_flight) => (!group.admits(in_flight)).then_some(Lease::NoRoom),
        Err(e) => Some(held(root, "could not count the concurrency group", &e)),
    }
}

fn held(root: &run::Model, what: &'static str, error: &DbErr) -> Lease {
    tracing::warn!(
        target: "recovery",
        run_id = %root.id,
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
