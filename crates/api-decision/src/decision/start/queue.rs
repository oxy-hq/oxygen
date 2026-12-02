//! Queueing a started run: the run row, its `agentic_runs` twin and its task in one
//! transaction, under the workspace's advisory lock that holds the in-flight cap.

use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy, TaskSpec};
use agentic_runtime::orchestrator::crud::queue::TaskScope;
use chrono::{Duration, Utc};
use entity::decision_runs;
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, PaginatorTrait,
    QueryFilter, Statement, TransactionTrait,
};
use serde_json::json;
use uuid::Uuid;

use super::super::payload::{DECISION_RUN_KIND, DecisionRunPayload};
use super::super::reconcile;
use super::super::store::{self, NewRun};
use super::{IN_FLIGHT_MAX_AGE_HOURS, StartError, internal};

/// The run row, its `agentic_runs` twin and its task, atomically, after the cap is checked
/// under the workspace's lock. A refusal rolls back (the transaction is dropped).
pub(super) async fn queue(
    db: &DatabaseConnection,
    payload: &DecisionRunPayload,
    run: NewRun,
    max_in_flight: u32,
) -> Result<(), StartError> {
    let txn = db.begin().await.map_err(internal("begin queue"))?;
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock($1)",
        [advisory_lock_key(payload.workspace_id).into()],
    ))
    .await
    .map_err(internal("lock the workspace's decision runs"))?;
    reconcile::close_lost(&txn, payload.workspace_id, None)
        .await
        .map_err(internal("close lost decision runs"))?;
    let holds_slot = match &payload.series {
        Some(tag) => series_in_flight(&txn, payload.workspace_id, tag.id).await?,
        None => false,
    };
    let in_flight = count_in_flight(&txn, payload.workspace_id).await?;
    if !holds_slot && in_flight >= u64::from(max_in_flight) {
        return Err(StartError::TooMany(format!(
            "{in_flight} decision runs are already queued or running in this workspace, the \
             limit is {max_in_flight}. Wait for one to finish, or cancel one; a run that never \
             finishes stops counting {IN_FLIGHT_MAX_AGE_HOURS}h after it was queued."
        )));
    }
    store::queue_run(&txn, run)
        .await
        .map_err(internal("queue decision run"))?;
    enqueue(&txn, payload).await?;
    txn.commit().await.map_err(internal("commit queue"))
}

async fn enqueue(
    db: &impl ConnectionTrait,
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
    agentic_runtime::crud::enqueue_task(
        db,
        &task_id,
        &task_id,
        None,
        &spec,
        Some(&retry_policy()),
        TaskScope::Global,
    )
    .await
    .map_err(internal("enqueue decision run"))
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
            retry_on: vec![agentic_runtime::worker::no_custom_executor(
                DECISION_RUN_KIND,
            )],
        }),
        fallback_targets: Vec::new(),
    }
}

/// Requests of `workspace_id` that count against the in-flight cap: runs queued or running,
/// and queued within [`IN_FLIGHT_MAX_AGE_HOURS`]; a backtest series' windows count once
/// ([`super::super::backtest_series`]). The start route refuses past the cap; the runs list
/// reports the same count.
pub(crate) async fn count_in_flight<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
) -> Result<u64, StartError> {
    let cutoff = Utc::now() - Duration::hours(IN_FLIGHT_MAX_AGE_HOURS);
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT (COUNT(*) FILTER (WHERE request -> 'series' IS NULL \
                     OR jsonb_typeof(request -> 'series') = 'null') \
                   + COUNT(DISTINCT request -> 'series' ->> 'id'))::bigint AS n \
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

/// Is a window of `series` already in flight? Its series holds a slot then, so another of
/// its windows needs none.
async fn series_in_flight<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    series: Uuid,
) -> Result<bool, StartError> {
    let cutoff = Utc::now() - Duration::hours(IN_FLIGHT_MAX_AGE_HOURS);
    let found = decision_runs::Entity::find()
        .filter(decision_runs::Column::WorkspaceId.eq(workspace_id))
        .filter(decision_runs::Column::Status.is_in(["queued", "running"]))
        .filter(decision_runs::Column::QueuedAt.gte(cutoff.fixed_offset()))
        .filter(sea_orm::sea_query::Expr::cust_with_values(
            "(request -> 'series' ->> 'id') = $1",
            [series.to_string()],
        ))
        .count(db)
        .await
        .map_err(internal("count the series' runs in flight"))?;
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
