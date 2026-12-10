//! Queueing a started run: the run row, its `agentic_runs` twin and its task in one
//! transaction, under the workspace's advisory lock that holds the in-flight cap.

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_core::task_queue::{NewTask, TaskQueue};
use chrono::{Duration, Utc};
use entity::decision_runs;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction,
    EntityTrait, PaginatorTrait, QueryFilter, Statement, TransactionTrait,
};
use serde_json::json;
use uuid::Uuid;

use super::super::payload::{DECISION_RUN_KIND, DecisionRunPayload};
use super::super::reconcile;
use super::super::store::{self, NewRun};
use super::{IN_FLIGHT_MAX_AGE_HOURS, StartError, internal};

/// Each run's row, its `agentic_runs` twin and its task, atomically, after the cap is checked
/// under the workspace's lock: one request's runs (a comparison's sides, a series' windows)
/// all queue or none do, and they share one slot of the cap (DE-13). A refusal rolls back
/// (the transaction is dropped).
pub(super) async fn queue(
    task_queue: &dyn TaskQueue<DatabaseTransaction>,
    db: &DatabaseConnection,
    runs: Vec<(&DecisionRunPayload, NewRun)>,
    max_in_flight: u32,
) -> Result<(), StartError> {
    let Some(&(first, _)) = runs.first() else {
        return Ok(());
    };
    let workspace_id = first.workspace_id;
    let txn = db.begin().await.map_err(internal("begin queue"))?;
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock($1)",
        [advisory_lock_key(workspace_id).into()],
    ))
    .await
    .map_err(internal("lock the workspace's decision runs"))?;
    reconcile::close_lost(&txn, workspace_id, None)
        .await
        .map_err(internal("close lost decision runs"))?;
    let holds_slot = match group_of(first) {
        Some((key, id)) => group_in_flight(&txn, workspace_id, key, id).await?,
        None => false,
    };
    let in_flight = count_in_flight(&txn, workspace_id).await?;
    if !holds_slot && in_flight >= u64::from(max_in_flight) {
        return Err(StartError::TooMany(format!(
            "{in_flight} decision runs are already queued or running in this workspace, the \
             limit is {max_in_flight}. Wait for one to finish, or cancel one; a run that never \
             finishes stops counting {IN_FLIGHT_MAX_AGE_HOURS}h after it was queued."
        )));
    }
    for (payload, run) in runs {
        store::queue_run(&txn, run)
            .await
            .map_err(internal("queue decision run"))?;
        enqueue(task_queue, &txn, payload).await?;
    }
    txn.commit().await.map_err(internal("commit queue"))
}

/// The request a run is one of, by its `request` key and id: a series' window or a
/// comparison's side. `None` for a run started on its own.
fn group_of(payload: &DecisionRunPayload) -> Option<(&'static str, Uuid)> {
    match (&payload.series, &payload.comparison) {
        (Some(s), _) => Some(("series", s.id)),
        (None, Some(c)) => Some(("comparison", c.id)),
        (None, None) => None,
    }
}

async fn enqueue(
    task_queue: &dyn TaskQueue<DatabaseTransaction>,
    db: &DatabaseTransaction,
    payload: &DecisionRunPayload,
) -> Result<(), StartError> {
    let task_id = payload.run_id.to_string();
    agentic_runtime::crud::insert_run(
        db,
        &task_id,
        &format!(
            "decision {} · {}",
            payload.decision_name,
            payload.mode.as_str()
        ),
        None,
        DECISION_RUN_KIND,
        Some(json!({
            "workspace_id": payload.workspace_id,
            "decision": payload.decision_name,
            "mode": payload.mode.as_str(),
        })),
        payload.workspace_id,
    )
    .await
    .map_err(internal("register decision run"))?;
    let spec = TaskSpec::Custom {
        kind: DECISION_RUN_KIND.to_string(),
        payload: serde_json::to_value(payload)
            .map_err(|e| StartError::Internal(format!("encode payload: {e}")))?,
    };
    let policy = retry_policy();
    let task = NewTask {
        task_id: &task_id,
        run_id: &task_id,
        parent_task_id: None,
        spec: &spec,
        policy: Some(&policy),
        scope: TaskScope::Global,
        available_at: None,
    };
    task_queue
        .enqueue(db, task)
        .await
        .map_err(|e| StartError::Internal(format!("enqueue decision run: {}", e.source)))
}

/// A node without the decision host fails the task as an unknown kind, and its run row
/// stays `queued` (nothing on that node writes it): the retry is what lands it on a node
/// that runs decisions. Only that failure is retried: a run that failed for real is closed
/// `failed` by the executor, and claiming it again would only end its task `done`.
pub fn retry_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 5,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: 15_000,
                max_delay_ms: 4 * 60_000,
            },
            retry_on: vec![agentic_core::task_executor::no_custom_executor(
                DECISION_RUN_KIND,
            )],
        }),
        fallback_targets: Vec::new(),
    }
}

/// Requests of `workspace_id` that count against the in-flight cap: runs queued or running,
/// and queued within [`IN_FLIGHT_MAX_AGE_HOURS`]; a backtest series' windows count once
/// ([`super::super::backtest_series`]), and so do a comparison's sides
/// ([`super::super::comparison`]). The start route refuses past the cap; the runs list
/// reports the same count.
pub(crate) async fn count_in_flight<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
) -> Result<u64, StartError> {
    let cutoff = Utc::now() - Duration::hours(IN_FLIGHT_MAX_AGE_HOURS);
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT (COUNT(*) FILTER (WHERE (request -> 'series' IS NULL \
                       OR jsonb_typeof(request -> 'series') = 'null') \
                     AND (request -> 'comparison' IS NULL \
                       OR jsonb_typeof(request -> 'comparison') = 'null')) \
                   + COUNT(DISTINCT request -> 'series' ->> 'id') \
                   + COUNT(DISTINCT request -> 'comparison' ->> 'id'))::bigint AS n \
             FROM decision_runs \
             WHERE workspace_id = $1 AND status IN ('queued', 'running') AND queued_at >= $2",
            [workspace_id.into(), cutoff.fixed_offset().into()],
        ))
        .await
        .map_err(internal("count in-flight decision runs"))?;
    let n: i64 = (row.map(|r| r.try_get("", "n")))
        .transpose()
        .map_err(internal("count in-flight decision runs"))?
        .unwrap_or(0);
    Ok(n.max(0) as u64)
}

/// Is a run of the request `id` (under `request -> key`) already in flight? The request
/// holds a slot then, so another of its runs needs none.
async fn group_in_flight<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    key: &'static str,
    id: Uuid,
) -> Result<bool, StartError> {
    let cutoff = Utc::now() - Duration::hours(IN_FLIGHT_MAX_AGE_HOURS);
    let found = decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(workspace_id))
        .filter(decision_runs::Column::Status.is_in(["queued", "running"]))
        .filter(decision_runs::Column::QueuedAt.gte(cutoff.fixed_offset()))
        .filter(sea_orm::sea_query::Expr::cust_with_values(
            format!("(request -> '{key}' ->> 'id') = $1"),
            [id.to_string()],
        ))
        .count(db)
        .await
        .map_err(internal("count the request's runs in flight"))?;
    Ok(found > 0)
}

/// Folded into every key, so the key is not the bare fold another subsystem might use.
const LOCK_NAMESPACE: u64 = u64::from_be_bytes(*b"oxy:dcsn");

/// The `pg_advisory_xact_lock` key that serialises starting runs in one workspace: the
/// UUID's two 8-byte halves XORed with [`LOCK_NAMESPACE`]. A fixed function of the bytes,
/// never a std hasher (not stable across Rust releases), so every binary of a mixed-version
/// rollout locks the same key (review M4). A collision between two workspaces costs a wait,
/// never a wrong count (the count filters by workspace).
pub fn advisory_lock_key(workspace_id: Uuid) -> i64 {
    let n = workspace_id.as_u128();
    (((n >> 64) as u64) ^ (n as u64) ^ LOCK_NAMESPACE) as i64
}
