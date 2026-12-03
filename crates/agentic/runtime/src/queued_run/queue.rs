//! Which starts go on the queue, the two reads a transport makes of a queued
//! run, the close of one nothing took, and why a queued chat started nothing.
//!
//! Out of `agentic_pipeline::queued_run` (depth agentic-4, B1), which
//! re-exports each item at its old path. They read the platform handle and the
//! runtime's queue and run rows only.

use crate::crud;
use crate::run_retire::queue_db_err;
use agentic_core::airconductor::TaskScope;
use agentic_core::task_queue::TaskQueue;
use sea_orm::{DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};

use crate::errors::PipelineError;
use crate::platform::{PlatformContext, Requester};

/// Which chat starts go on the queue, from what the request asked for.
///
/// A plain analytics chat does, started by a request that resolved who asked.
/// Everything else is built and driven in the request's process:
///
/// * **auto-accept**: the request asked for every question to be accepted,
///   which a queued run does not carry;
/// * **a workspace preview's** platform, which holds every write in that
///   process — a driver elsewhere has no such hold;
/// * **a start on a branch** (`?branch=`): its context is built on that
///   branch's working copy and revision, and a driver rebuilds the promoted
///   one, so the agent checked at the start is not the agent that would run;
/// * **no requester**: the only other context a driver has is its own, with no
///   subject.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatAdmission {
    pub auto_accept: bool,
    pub working_copy_branch: Option<String>,
}

impl ChatAdmission {
    /// The requester to run the chat as, when this start goes on the queue.
    pub fn queueable(&self, platform: &dyn PlatformContext) -> Option<Requester> {
        if self.auto_accept || self.working_copy_branch.is_some() || platform.is_workspace_preview()
        {
            return None;
        }
        platform.requester()
    }
}

/// Which agentic-workflow run starts go on the queue: one started for a
/// requester, not on a workspace preview's platform (it holds every write in
/// its own process) and not on a `?branch=` (its context is that branch's, and
/// a driver would rebuild the promoted one, so the file the request named is
/// not the file that would run). The rest keep their co-located coordinator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationAdmission {
    pub working_copy_branch: Option<String>,
}

impl AutomationAdmission {
    /// The requester to run the workflow as, when this start goes on the queue.
    pub fn queueable(&self, platform: &dyn PlatformContext) -> Option<Requester> {
        if self.working_copy_branch.is_some() || platform.is_workspace_preview() {
            return None;
        }
        platform.requester()
    }
}

/// Was `run_id` put on the Global queue — its root entry is not owned by a
/// scoped coordinator in the process that started it? True for a run a queued
/// start seeded and for one whose answer was already queued
/// ([`crate::queued_answer`]), whatever the entry's status now (a parked root's
/// claim is `completed`). False for a run driven in its request's process, and
/// for one with no entry. The entry is read through `queue`; a stored status
/// no `QueueStatus` names is an error (domain AC1e-0c-2).
pub async fn started_on_the_queue(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseConnection>,
    run_id: &str,
) -> Result<bool, DbErr> {
    Ok(queue
        .entry(db, run_id)
        .await
        .map_err(queue_db_err)?
        .is_some_and(|entry| entry.scope == TaskScope::Global))
}

/// Is `run_id` held by the queue — a `Global` entry that is `queued` or
/// `claimed`, so a driver anywhere has it or is about to take it? Such a run is
/// that driver's to close on a cancel: it turns the durable flag into a proper
/// `cancelled` within about 5 s. A scoped entry belongs to a coordinator in the
/// process that started it, which answers for it there. Read through
/// `queue`, as [`started_on_the_queue`] is.
pub async fn held_by_the_queue(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseConnection>,
    run_id: &str,
) -> Result<bool, DbErr> {
    Ok(queue
        .entry(db, run_id)
        .await
        .map_err(queue_db_err)?
        .is_some_and(|entry| entry.scope == TaskScope::Global && entry.status.is_live()))
}

/// Why `agentic_pipeline::queued_run::queue_chat` started nothing.
#[derive(Debug, thiserror::Error)]
pub enum QueueChatError {
    /// The agent cannot start: what `PipelineBuilder::start` would have said.
    #[error(transparent)]
    Agent(PipelineError),
    #[error("could not queue the chat: {0}")]
    Seed(DbErr),
}

/// Close `run_id` as `cancelled` if it was put on the Global queue and no
/// driver ever took it; otherwise write nothing. Returns whether it closed.
///
/// For a cancel, after the durable flag is written. Left to its driver, a run
/// nothing will ever drive (a working-copy `compile` on a deployment with no
/// IDE node) stays `running` with a `queued` entry for good. "Never taken" is
/// one transaction, serialised against a driver by the run row's lock (the
/// lease is taken by an `UPDATE` of that row) and by the claim's own
/// `queue_status = 'queued'` predicate:
///
/// - the run is not terminal and holds no live lease: `driver_id` is null,
///   or its heartbeat is older than [`crud::DRIVER_LEASE_TTL_SECS`], the same
///   test `crud::try_acquire_driver` applies;
/// - its root entry is `Global` (`scope_owned = false`), `queued`, and has
///   `claim_count = 0`: a claim released back to the queue has been taken
///   once, so its driver may have written to the run.
///
/// The entry is cancelled by a conditional `UPDATE`: a claim that lands first
/// matches nothing here and wins, and the run is then left alone. Only when
/// it matched are the rest of the tree's live rows cancelled and the run
/// transitioned, so the two never disagree. The tree's other live rows are
/// cancelled through `queue`, on the same transaction.
pub async fn close_if_never_claimed(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    run_id: &str,
) -> Result<bool, DbErr> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    let txn = db.begin().await?;
    let pg = DatabaseBackend::Postgres;
    // Lock the run first: a driver taking the lease blocks on this row.
    let idle = txn
        .query_one_raw(Statement::from_sql_and_values(
            pg,
            "SELECT id FROM agentic_runs \
             WHERE id = $1 \
               AND COALESCE(task_status, '') <> ALL (ARRAY['done','failed','cancelled','timed_out']) \
               AND (driver_id IS NULL OR driver_heartbeat_at IS NULL \
                    OR driver_heartbeat_at < now() - make_interval(secs => $2)) \
             FOR UPDATE",
            [run_id.into(), (crud::DRIVER_LEASE_TTL_SECS as i32).into()],
        ))
        .await?;
    if idle.is_none() {
        return Ok(false);
    }
    let root = txn
        .execute_raw(Statement::from_sql_and_values(
            pg,
            "UPDATE agentic_task_queue SET queue_status = 'cancelled', updated_at = now() \
             WHERE task_id = $1 AND scope_owned = false \
               AND queue_status = 'queued' AND claim_count = 0",
            [run_id.into()],
        ))
        .await?;
    if root.rows_affected() != 1 {
        return Ok(false);
    }
    queue
        .cancel_for_run(&txn, run_id)
        .await
        .map_err(queue_db_err)?;
    crud::transition_run_in(
        &txn,
        run_id,
        "cancelled",
        None,
        None,
        Some("cancelled by user"),
    )
    .await?;
    txn.commit().await?;
    Ok(true)
}
