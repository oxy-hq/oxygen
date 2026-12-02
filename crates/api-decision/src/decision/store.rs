//! Persisting a decision run as it happens.
//!
//! Same shape as `simulation::store`: the row is written `queued` by the handler, a worker
//! claims it with a guarded update, and every terminal write is guarded so the first one
//! wins. The scenario-metrics table is the resume checkpoint: a batch is saved atomically,
//! and looked up per `(candidate, scenario)` pair, never by a batch hash, so a re-planned
//! run reuses whatever pairs it already scored.

use chrono::Utc;
use entity::{decision_run_candidates, decision_runs};
use sea_orm::sea_query::{Expr, Func, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder, TransactionTrait, UpdateMany,
};
use serde_json::Value;
use uuid::Uuid;

mod checkpoint;
mod pin;

pub use checkpoint::{load_batch, save_batch};
pub use pin::{PinnedInputs, pin_entities, pin_inputs, pinned_entities};

/// Rows per `INSERT` for the totals table (5 bind parameters each, well under Postgres' 65535).
const TOTALS_CHUNK: usize = 5000;

/// Everything the handler knows when it queues a run.
#[derive(Debug, Clone)]
pub struct NewRun {
    pub run_id: Uuid,
    pub workspace_id: Uuid,
    pub revision_id: Uuid,
    pub decision_name: String,
    pub app_slug: Option<String>,
    pub environment: Option<String>,
    /// `optimize` | `evaluate`.
    pub mode: String,
    /// A `u64` bit-cast to `i64`.
    pub seed: i64,
    pub spec_hash: String,
    pub control_schema_revision: Option<String>,
    /// The module and loader hashes are queued empty (`""`): the executor writes them
    /// on the run's first start ([`pin_inputs`]) and compares them on a resume.
    pub module_hash: String,
    pub initial_state_hash: String,
    pub current_parameters_hash: String,
    pub inputs_as_of: Value,
    pub parameter_space: Value,
    pub budgets: Value,
    pub request: Value,
}

/// One reported candidate. `scenarios_scored == 0` is unscored and must not be passed here.
#[derive(Debug, Clone)]
pub struct NewCandidate {
    pub ordinal: i32,
    /// `baseline` | `top` | `infeasible` | `evaluated`.
    pub role: String,
    pub parameters: Value,
    pub scenarios_scored: i32,
    pub score: Value,
    pub metrics: Value,
    pub vs_baseline: Option<Value>,
}

/// What a run that stopped (done or partial) leaves behind.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub candidates: Vec<NewCandidate>,
    pub sensitivity: Option<Value>,
    pub batches_done: i32,
    pub detail_status: Option<String>,
    /// `decision_runs.input_notes`, once the run's sources were read after the engine.
    pub input_notes: Option<Value>,
    /// `decision_runs.backtest`: a backtest's simulated outputs against the actuals.
    pub backtest: Option<Value>,
}

/// What a claim write found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Claim {
    /// The row moved to `running`; this attempt owns it.
    Claimed,
    /// The run is already terminal (or gone). The attempt must not write.
    AlreadyClosed,
}

/// Statuses a run may be claimed, or terminally written, out of. Naming what is allowed
/// means a status added later refuses until someone decides it belongs here.
pub const CLAIMABLE: [&str; 2] = ["queued", "running"];

/// Write the run row in `queued`. Generic over the connection so the handler can do it in
/// the same transaction as the task that executes it.
pub async fn queue_run(db: &impl ConnectionTrait, run: NewRun) -> Result<(), DbErr> {
    let (listed, series) = (listed_apps(&run.request), series_id(&run.request));
    decision_runs::Entity::insert(decision_runs::ActiveModel {
        run_id: Set(run.run_id),
        workspace_id: Set(run.workspace_id),
        revision_id: Set(run.revision_id),
        decision_name: Set(run.decision_name),
        app_slug: Set(run.app_slug),
        environment: Set(run.environment),
        mode: Set(run.mode),
        status: Set("queued".to_string()),
        seed: Set(run.seed),
        spec_hash: Set(run.spec_hash),
        control_schema_revision: Set(run.control_schema_revision),
        module_hash: Set(run.module_hash),
        initial_state_hash: Set(run.initial_state_hash),
        current_parameters_hash: Set(run.current_parameters_hash),
        inputs_as_of: Set(run.inputs_as_of),
        parameter_space: Set(run.parameter_space),
        budgets: Set(run.budgets),
        request: Set(run.request),
        listed_apps: Set(Some(listed)),
        series_id: Set(series),
        batches_done: Set(0),
        queued_at: Set(Utc::now().into()),
        // The results, progress and timestamps a run fills in later: null when queued.
        ..Default::default()
    })
    .exec_without_returning(db)
    .await
    .map(|_| ())
}

/// The slugs of the apps that listed the run (`request.apps`), for `listed_apps`: the list
/// filters on that indexed column rather than on the request.
fn listed_apps(request: &Value) -> Value {
    let mut apps: Vec<&str> = (request.get("apps").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|l| l.get("app").and_then(Value::as_str))
        .collect();
    apps.sort_unstable();
    apps.dedup();
    serde_json::json!(apps)
}

/// The backtest series the run is a window of (`request.series.id`), for `series_id`.
fn series_id(request: &Value) -> Option<Uuid> {
    (request.get("series"))
        .and_then(|s| s.get("id"))
        .and_then(Value::as_str)
        .and_then(|id| id.parse().ok())
}

fn guarded() -> UpdateMany<decision_runs::Entity> {
    decision_runs::Entity::update_many().filter(decision_runs::Column::Status.is_in(CLAIMABLE))
}

/// Flip a claimable row to `running`. One guarded statement, so a late second attempt at a
/// payload cannot resurrect a run another attempt already closed.
///
/// `started_at` is set once, by the first claim: a re-claim keeps it, so wall time is
/// measured from the run's original start and a crash-looping run cannot outlive its wall
/// budget (ruling R16).
pub async fn mark_running(db: &DatabaseConnection, run_id: Uuid) -> Result<Claim, DbErr> {
    let moved = guarded()
        .col_expr(decision_runs::Column::Status, Expr::value("running"))
        .col_expr(
            decision_runs::Column::StartedAt,
            Func::coalesce([
                Expr::col(decision_runs::Column::StartedAt),
                Expr::value(Utc::now().fixed_offset()),
            ])
            .into(),
        )
        .filter(decision_runs::Column::RunId.eq(run_id))
        .exec(db)
        .await?;
    Ok(if moved.rows_affected == 0 {
        Claim::AlreadyClosed
    } else {
        Claim::Claimed
    })
}

/// Record progress. Guarded like the terminal writes: a closed run's counters are evidence.
pub async fn record_progress(
    db: &DatabaseConnection,
    run_id: Uuid,
    batches_done: i32,
    batches_planned: Option<i32>,
) -> Result<(), DbErr> {
    guarded()
        .col_expr(
            decision_runs::Column::BatchesDone,
            Expr::value(batches_done),
        )
        .col_expr(
            decision_runs::Column::BatchesPlanned,
            Expr::value(batches_planned),
        )
        .filter(decision_runs::Column::RunId.eq(run_id))
        .exec(db)
        .await
        .map(|_| ())
}

async fn close(
    db: &DatabaseConnection,
    run_id: Uuid,
    status: &str,
    partial_reason: Option<String>,
    outcome: Outcome,
) -> Result<bool, DbErr> {
    let txn = db.begin().await?;
    let moved = guarded()
        .col_expr(decision_runs::Column::Status, Expr::value(status))
        .col_expr(
            decision_runs::Column::FinishedAt,
            Expr::value(Utc::now().fixed_offset()),
        )
        .col_expr(
            decision_runs::Column::BatchesDone,
            Expr::value(outcome.batches_done),
        )
        .col_expr(
            decision_runs::Column::PartialReason,
            Expr::value(partial_reason),
        )
        .col_expr(
            decision_runs::Column::DetailStatus,
            Expr::value(outcome.detail_status),
        )
        .col_expr(
            decision_runs::Column::Sensitivity,
            Expr::value(outcome.sensitivity),
        )
        .col_expr(
            decision_runs::Column::InputNotes,
            Expr::value(outcome.input_notes),
        )
        .col_expr(
            decision_runs::Column::Backtest,
            Expr::value(outcome.backtest),
        )
        .filter(decision_runs::Column::RunId.eq(run_id))
        .exec(&txn)
        .await?;
    if moved.rows_affected == 0 {
        txn.rollback().await?;
        return Ok(false);
    }
    insert_candidates(&txn, run_id, outcome.candidates).await?;
    txn.commit().await?;
    Ok(true)
}

/// The run's reported candidates, in the closing transaction; one already stored is kept.
async fn insert_candidates(
    txn: &impl ConnectionTrait,
    run_id: Uuid,
    candidates: Vec<NewCandidate>,
) -> Result<(), DbErr> {
    if candidates.is_empty() {
        return Ok(());
    }
    let rows = candidates
        .into_iter()
        .map(|c| decision_run_candidates::ActiveModel {
            run_id: Set(run_id),
            ordinal: Set(c.ordinal),
            role: Set(c.role),
            parameters: Set(c.parameters),
            scenarios_scored: Set(c.scenarios_scored),
            score: Set(c.score),
            metrics: Set(c.metrics),
            vs_baseline: Set(c.vs_baseline),
        });
    decision_run_candidates::Entity::insert_many(rows)
        .on_conflict(
            OnConflict::columns([
                decision_run_candidates::Column::RunId,
                decision_run_candidates::Column::Ordinal,
            ])
            .do_nothing()
            .to_owned(),
        )
        .exec_without_returning(txn)
        .await?;
    Ok(())
}

/// Close a run `done`, with its candidates. `false` when it was already closed (first
/// terminal write wins; nothing was written).
pub async fn finish_run(
    db: &DatabaseConnection,
    run_id: Uuid,
    outcome: Outcome,
) -> Result<bool, DbErr> {
    close(db, run_id, "done", None, outcome).await
}

/// Close a run `partial` (budget or stop reached), keeping what it produced.
pub async fn finish_partial(
    db: &DatabaseConnection,
    run_id: Uuid,
    reason: String,
    outcome: Outcome,
) -> Result<bool, DbErr> {
    close(db, run_id, "partial", Some(reason), outcome).await
}

async fn close_bare(
    db: &impl ConnectionTrait,
    run_id: Uuid,
    status: &str,
    error: Option<String>,
) -> Result<bool, DbErr> {
    let moved = guarded()
        .col_expr(decision_runs::Column::Status, Expr::value(status))
        .col_expr(decision_runs::Column::Error, Expr::value(error))
        .col_expr(
            decision_runs::Column::FinishedAt,
            Expr::value(Utc::now().fixed_offset()),
        )
        .filter(decision_runs::Column::RunId.eq(run_id))
        .exec(db)
        .await?;
    Ok(moved.rows_affected > 0)
}

/// Close a run `failed`. Its stored batches stay, as evidence: `failed` is not claimable, so
/// nothing resumes from them.
pub async fn fail_run(
    db: &impl ConnectionTrait,
    run_id: Uuid,
    error: String,
) -> Result<bool, DbErr> {
    close_bare(db, run_id, "failed", Some(error)).await
}

/// Close a run `cancelled`.
pub async fn cancel_run(db: &DatabaseConnection, run_id: Uuid) -> Result<bool, DbErr> {
    close_bare(db, run_id, "cancelled", None).await
}

pub async fn get_run(
    db: &DatabaseConnection,
    run_id: Uuid,
) -> Result<Option<decision_runs::Model>, DbErr> {
    decision_runs::Entity::find_by_id(run_id).one(db).await
}

pub async fn list_candidates(
    db: &DatabaseConnection,
    run_id: Uuid,
) -> Result<Vec<decision_run_candidates::Model>, DbErr> {
    decision_run_candidates::Entity::find()
        .filter(decision_run_candidates::Column::RunId.eq(run_id))
        .order_by_asc(decision_run_candidates::Column::Ordinal)
        .all(db)
        .await
}
