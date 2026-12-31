//! An Airconductor pipeline's run record and its page tasks
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §5.6, §5.2
//! step 7, §10).
//!
//! - [`start_incremental_run`]: a cron fire creates a `pipeline_runs` row and
//!   queues its first page in **one** transaction, so no crash leaves a run
//!   with no page. A fire that meets a live run records itself on it
//!   (`coalesced_fires + 1`) and queues nothing, even when that run has
//!   stalled: the stall sweeper (`crate::pipeline_control_store::sweep_stalled`)
//!   finishes or ends a stalled run, so a fire never fails one a re-queued page
//!   could still finish (phase 2d).
//! - [`seed_page_in`]: one page task, as a root run of its own, stamped with
//!   its app scope, the pipeline's concurrency group (`max: 1`) and the source
//!   function's name (so an app hold or a function pause holds it), and queued
//!   under the page's identity key.
//! - [`commit_page_in`]: the run record's side of a page's state save: its
//!   progress, the page's `pipeline_pages` row and the next page, on the
//!   caller's transaction.
//! - [`record_page_error`]: a page attempt's failure on its run, retried or
//!   not, so the status shows why a live run is not moving. The next page
//!   that commits clears it.
//! - [`end_run`]: a run's last word, written once.
//!
//! Nothing here is org data: ids, counts and table names only (§10).

use std::collections::BTreeMap;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskPolicy;
use agentic_core::pipeline_task::{
    PIPELINE_PAGE_KIND, PipelinePageTask, page_retry_policy, pipeline_group, resource_state_name,
};
use agentic_core::task_queue::{Enqueued, NewTask, TaskQueue};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, DbErr, QueryResult,
    Statement, TransactionTrait, Value,
};
use uuid::Uuid;

/// The statuses of a live run.
pub const LIVE: [&str; 2] = ["queued", "running"];

/// One `pipeline_runs` row, as the page executor reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub app_id: Uuid,
    pub environment: String,
    pub pipeline: String,
    pub kind: String,
    pub status: String,
    pub run_seq: i64,
    pub epochs_at_start: BTreeMap<String, i64>,
    pub current_resource: Option<String>,
    pub current_chunk: Option<i32>,
    pub current_page_seq: i32,
    pub pages_done: i32,
    pub rows_by_table: BTreeMap<String, i64>,
    /// Seconds since the run started (its first page), or since it was
    /// created when no page has started.
    pub age_secs: i64,
}

impl RunRow {
    pub fn is_live(&self) -> bool {
        LIVE.contains(&self.status.as_str())
    }
}

pub(crate) fn db_err(e: impl std::fmt::Display) -> DbErr {
    DbErr::Custom(e.to_string())
}

fn json_map<T: serde::de::DeserializeOwned + Default>(
    row: &QueryResult,
    col: &str,
) -> Result<T, DbErr> {
    let v: serde_json::Value = row.try_get("", col)?;
    if v.is_null() {
        return Ok(T::default());
    }
    serde_json::from_value(v).map_err(db_err)
}

pub(crate) fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values)
}

pub(crate) const RUN_COLUMNS: &str = "id, workspace_id, app_id, environment, pipeline, kind, status, run_seq, \
     epochs_at_start, current_resource, current_chunk, current_page_seq, pages_done, \
     rows_by_table, \
     CAST(EXTRACT(EPOCH FROM now() - coalesce(started_at, created_at)) AS bigint) AS age_secs";

pub(crate) fn run_row(row: &QueryResult) -> Result<RunRow, DbErr> {
    Ok(RunRow {
        id: row.try_get("", "id")?,
        workspace_id: row.try_get("", "workspace_id")?,
        app_id: row.try_get("", "app_id")?,
        environment: row.try_get("", "environment")?,
        pipeline: row.try_get("", "pipeline")?,
        kind: row.try_get("", "kind")?,
        status: row.try_get("", "status")?,
        run_seq: row.try_get("", "run_seq")?,
        epochs_at_start: json_map(row, "epochs_at_start")?,
        current_resource: row.try_get("", "current_resource")?,
        current_chunk: row.try_get("", "current_chunk")?,
        current_page_seq: row.try_get("", "current_page_seq")?,
        pages_done: row.try_get("", "pages_done")?,
        rows_by_table: json_map(row, "rows_by_table")?,
        age_secs: row.try_get("", "age_secs")?,
    })
}

/// The run `run_id`, if it exists.
pub async fn read_run<C: ConnectionTrait>(db: &C, run_id: Uuid) -> Result<Option<RunRow>, DbErr> {
    let sql = format!("SELECT {RUN_COLUMNS} FROM pipeline_runs WHERE id = $1");
    db.query_one_raw(stmt(&sql, vec![run_id.into()]))
        .await?
        .map(|r| run_row(&r))
        .transpose()
}

/// Each resource's epoch now, 0 for a resource with no state row yet: the
/// run's `epochs_at_start` (§5.6). Read in the transaction that creates the
/// run.
pub async fn read_epochs<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    (app_id, env, pipeline): (Uuid, &str, &str),
    resources: &[String],
) -> Result<BTreeMap<String, i64>, DbErr> {
    let prefix = resource_state_name(app_id, env, pipeline, "");
    let rows = db
        .query_all_raw(stmt(
            "SELECT pipeline_name, epoch FROM airway_workspace_pipeline_state \
             WHERE workspace_id = $1 AND starts_with(pipeline_name, $2)",
            vec![workspace_id.into(), prefix.clone().into()],
        ))
        .await?;
    let mut found = BTreeMap::new();
    for row in rows {
        let name: String = row.try_get("", "pipeline_name")?;
        let epoch: i64 = row.try_get("", "epoch")?;
        if let Some(resource) = name.strip_prefix(&prefix) {
            found.insert(resource.to_string(), epoch);
        }
    }
    Ok(resources
        .iter()
        .map(|r| (r.clone(), found.get(r).copied().unwrap_or(0)))
        .collect())
}

/// A page to queue, and what its root run is stamped with.
pub struct PageSeed<'a> {
    pub workspace_id: Uuid,
    /// The pipeline's source function: an operator's pause of it holds its
    /// pages (`crate::function_hold`).
    pub source_function: &'a str,
    pub task: &'a PipelinePageTask,
}

/// Queue one page (module docs). `Joined` when a live task already holds the
/// page's key: a reclaimed claim queued it first. The caller keeps its
/// transaction either way: a join must never roll back the state save it
/// rides with.
pub async fn seed_page_in(
    txn: &DatabaseTransaction,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    seed: PageSeed<'_>,
) -> Result<Enqueued, DbErr> {
    let task = seed.task;
    let metadata = serde_json::json!({
        "trigger": "pipeline",
        "pipeline": task.pipeline,
        "pipeline_run_id": task.run_id,
        "resource": task.resource,
        "page_seq": task.page_seq,
    });
    let root = RootSeed {
        workspace_id: seed.workspace_id,
        source_function: seed.source_function,
        pipeline: (task.app_id, &task.env, &task.pipeline),
        kind: PIPELINE_PAGE_KIND,
        spec: task.spec(),
        key: task.dedupe_key(),
        metadata,
    };
    seed_root_in(txn, queue, root).await
}

/// One root run of a pipeline's group, and its queued task.
pub(crate) struct RootSeed<'a> {
    pub(crate) workspace_id: Uuid,
    pub(crate) source_function: &'a str,
    pub(crate) pipeline: (Uuid, &'a str, &'a str),
    pub(crate) kind: &'static str,
    pub(crate) spec: agentic_core::delegation::TaskSpec,
    pub(crate) key: agentic_core::task_queue::DedupeKey,
    pub(crate) metadata: serde_json::Value,
}

/// Queue a pipeline task as a root run of its own, stamped with its app
/// scope, the pipeline's concurrency group (`max: 1`) and the source
/// function's name (so an app hold or a function pause holds it), under its
/// key, in a savepoint so a join leaves nothing behind.
pub(crate) async fn seed_root_in(
    txn: &DatabaseTransaction,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    seed: RootSeed<'_>,
) -> Result<Enqueued, DbErr> {
    let (app_id, env, pipeline) = seed.pipeline;
    let scope = crate::app_hold::app_scope(&app_id.to_string(), Some(env));
    let group = pipeline_group(&scope, pipeline)
        .ok_or_else(|| db_err(format!("pipeline {pipeline:?} has no concurrency group")))?;
    // One row per task: a joined enqueue must not leave it behind, and the
    // key is the task's identity, so a savepoint keeps the outer save.
    let inner = txn.begin().await?;
    let run_id = Uuid::new_v4().to_string();
    let mut metadata = seed.metadata;
    metadata[crate::crud::RUN_ENVIRONMENT_KEY] = serde_json::Value::String(env.to_string());
    crate::crud::insert_run(
        &inner,
        &run_id,
        &format!("pipeline:{app_id}/{env}/{pipeline}"),
        None,
        seed.kind,
        Some(metadata),
        seed.workspace_id,
    )
    .await?;
    crate::app_hold::stamp_app_scope(&inner, &run_id, &scope, seed.source_function).await?;
    inner
        .execute_raw(stmt(
            "UPDATE agentic_runs SET concurrency_key = $1, concurrency_max = $2 WHERE id = $3",
            vec![
                group.key.into(),
                i32::try_from(group.max).unwrap_or(1).into(),
                run_id.clone().into(),
            ],
        ))
        .await?;
    let policy = TaskPolicy {
        retry: Some(page_retry_policy()),
        fallback_targets: Vec::new(),
    };
    let new_task = NewTask {
        task_id: &run_id,
        run_id: &run_id,
        parent_task_id: None,
        spec: &seed.spec,
        policy: Some(&policy),
        scope: TaskScope::Global,
        available_at: None,
    };
    let enqueued = queue
        .enqueue_once(&inner, new_task, &seed.key)
        .await
        .map_err(db_err)?;
    match enqueued {
        Enqueued::Queued => inner.commit().await?,
        Enqueued::Joined { .. } => inner.rollback().await?,
    }
    Ok(enqueued)
}

/// A cron fire's request for an incremental run.
pub struct NewRun<'a> {
    pub workspace_id: Uuid,
    pub app_id: Uuid,
    pub environment: &'a str,
    pub pipeline: &'a str,
    /// `scheduled` for a cron fire.
    pub trigger: &'a str,
    /// The pipeline's resources, in the order the run walks them.
    pub resources: &'a [String],
    pub source_function: &'a str,
}

/// What [`start_incremental_run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStart {
    /// A run was created and its first page queued.
    Created(Uuid),
    /// A live run absorbed the fire.
    Coalesced(Uuid),
}

/// Create an incremental run and queue its first page, or join the live one
/// (module docs).
pub async fn start_incremental_run(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    new: NewRun<'_>,
) -> Result<RunStart, DbErr> {
    let Some(first) = new.resources.first() else {
        return Err(db_err(format!(
            "pipeline {:?} has no resources",
            new.pipeline
        )));
    };
    let txn = db.begin().await?;
    if let Some(live) = live_run(&txn, &new).await? {
        return coalesce(txn, live.id).await;
    }
    let Some((run_id, epochs)) = insert_incremental_run(&txn, &new, first).await? else {
        // Two requests sent together both found no live run above; the
        // index let the other insert, and this statement sees its row.
        let live = live_run(&txn, &new)
            .await?
            .ok_or_else(|| db_err("a concurrent run request ended before it could be read"))?;
        return coalesce(txn, live.id).await;
    };
    let task = PipelinePageTask {
        app_id: new.app_id,
        env: new.environment.to_string(),
        pipeline: new.pipeline.to_string(),
        run_id,
        resource: first.clone(),
        chunk: 0,
        page_seq: 1,
        epoch: epochs.get(first).copied().unwrap_or(0),
    };
    let seed = PageSeed {
        workspace_id: new.workspace_id,
        source_function: new.source_function,
        task: &task,
    };
    let _ = seed_page_in(&txn, queue, seed).await?;
    txn.commit().await?;
    Ok(RunStart::Created(run_id))
}

/// Record a request on the live run `live` and queue nothing.
async fn coalesce(txn: DatabaseTransaction, live: Uuid) -> Result<RunStart, DbErr> {
    txn.execute_raw(stmt(
        "UPDATE pipeline_runs SET coalesced_fires = coalesced_fires + 1 WHERE id = $1",
        vec![live.into()],
    ))
    .await?;
    txn.commit().await?;
    Ok(RunStart::Coalesced(live))
}

/// Insert a queued incremental run whose `epochs_at_start` are the
/// resources' epochs now, read on the same transaction (§5.6). `None` when
/// a concurrent request inserted the live run first: the partial unique
/// index `pipeline_runs_one_live` refuses a second, and this statement
/// waits for the other to commit and inserts nothing.
async fn insert_incremental_run(
    txn: &DatabaseTransaction,
    new: &NewRun<'_>,
    first: &str,
) -> Result<Option<(Uuid, BTreeMap<String, i64>)>, DbErr> {
    let epochs = read_epochs(
        txn,
        new.workspace_id,
        (new.app_id, new.environment, new.pipeline),
        new.resources,
    )
    .await?;
    let run_id = Uuid::new_v4();
    let epochs_json = serde_json::to_value(&epochs).map_err(db_err)?;
    let inserted = txn
        .execute_raw(stmt(
            "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, \
            epochs_at_start, current_resource, current_page_seq) \
         VALUES ($1, $2, $3, $4, $5, 'incremental', $6, 'queued', $7, $8, 0) \
         ON CONFLICT (app_id, environment, pipeline, kind) \
           WHERE status IN ('queued', 'running') AND kind IN ('incremental', 'backfill') \
         DO NOTHING",
            vec![
                run_id.into(),
                new.workspace_id.into(),
                new.app_id.into(),
                new.environment.into(),
                new.pipeline.into(),
                new.trigger.into(),
                epochs_json.into(),
                first.into(),
            ],
        ))
        .await?;
    Ok((inserted.rows_affected() > 0).then_some((run_id, epochs)))
}

async fn live_run(txn: &DatabaseTransaction, new: &NewRun<'_>) -> Result<Option<RunRow>, DbErr> {
    let sql = format!(
        "SELECT {RUN_COLUMNS} FROM pipeline_runs \
         WHERE app_id = $1 AND environment = $2 AND pipeline = $3 AND kind = 'incremental' \
           AND status IN ('queued', 'running') FOR UPDATE"
    );
    txn.query_one_raw(stmt(
        &sql,
        vec![
            new.app_id.into(),
            new.environment.into(),
            new.pipeline.into(),
        ],
    ))
    .await?
    .map(|r| run_row(&r))
    .transpose()
}

/// Where a committed page leaves its run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    /// `None`: every resource is done.
    pub resource: Option<String>,
    pub chunk: Option<i32>,
    pub page_seq: i32,
}

/// The run record's side of one committed page.
pub struct PageCommit<'a> {
    pub run_id: Uuid,
    pub resource: &'a str,
    pub chunk: i32,
    pub page_seq: i32,
    pub load_id: &'a str,
    /// The queue task that ran the page.
    pub task_id: Option<Uuid>,
    /// Rows this page wrote, per table (0 for a replayed load).
    pub rows: &'a BTreeMap<String, i64>,
    pub position: Position,
    /// The next page, when there is one.
    pub next: Option<&'a PipelinePageTask>,
    pub workspace_id: Uuid,
    pub source_function: &'a str,
}

/// Write the page's progress, its `pipeline_pages` row and its successor, on
/// the transaction that saves its state (§5.2 step 7). A committed page
/// clears the run's latest page error: a page that failed and then committed
/// on a retry leaves a run that recovered, and its status shows no error. `false` when the run
/// is no longer live: the caller rolls the whole transaction back.
pub async fn commit_page_in(
    txn: &DatabaseTransaction,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    commit: PageCommit<'_>,
) -> Result<bool, DbErr> {
    let rows = serde_json::to_value(commit.rows).map_err(db_err)?;
    let advanced = txn
        .execute_raw(stmt(
            "UPDATE pipeline_runs SET \
               status = 'running', started_at = coalesce(started_at, now()), \
               pages_done = pages_done + 1, \
               rows_by_table = (SELECT coalesce(jsonb_object_agg(k, v), '{}'::jsonb) FROM ( \
                   SELECT k, sum(v::bigint) AS v FROM ( \
                     SELECT key AS k, value::text AS v FROM jsonb_each(rows_by_table) \
                     UNION ALL SELECT key, value::text FROM jsonb_each($2::jsonb)) t \
                   GROUP BY k) s), \
               current_resource = $3, current_chunk = $4, current_page_seq = $5, \
               last_page_error_code = NULL, last_page_error_text = NULL, \
               last_page_error_resource = NULL, last_page_error_attempt = NULL, \
               last_page_error_at = NULL \
             WHERE id = $1 AND status IN ('queued', 'running')",
            vec![
                commit.run_id.into(),
                rows.clone().into(),
                commit.position.resource.clone().into(),
                commit.position.chunk.into(),
                commit.position.page_seq.into(),
            ],
        ))
        .await?;
    if advanced.rows_affected() == 0 {
        return Ok(false);
    }
    txn.execute_raw(stmt(
        "INSERT INTO pipeline_pages \
           (run_id, resource, chunk, page_seq, load_id, task_id, rows_by_table, status, \
            started_at, finished_at) \
         VALUES ($1, $2, $3, $4, $5::uuid, $6, $7, 'committed', now(), now()) \
         ON CONFLICT (run_id, resource, chunk, page_seq) DO UPDATE SET \
           load_id = excluded.load_id, task_id = excluded.task_id, \
           rows_by_table = excluded.rows_by_table, status = 'committed', finished_at = now()",
        vec![
            commit.run_id.into(),
            commit.resource.into(),
            commit.chunk.into(),
            commit.page_seq.into(),
            commit.load_id.into(),
            commit.task_id.into(),
            rows.into(),
        ],
    ))
    .await?;
    if let Some(next) = commit.next {
        let seed = PageSeed {
            workspace_id: commit.workspace_id,
            source_function: commit.source_function,
            task: next,
        };
        let _ = seed_page_in(txn, queue, seed).await?;
    }
    Ok(true)
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEnd {
    /// `succeeded`, `failed` or `superseded`.
    pub status: &'static str,
    pub error_code: Option<String>,
    /// Capped at 300 characters when written.
    pub error_text: Option<String>,
}

impl RunEnd {
    pub fn succeeded() -> Self {
        Self {
            status: "succeeded",
            error_code: None,
            error_text: None,
        }
    }

    pub fn failed(code: &str, text: &str) -> Self {
        Self {
            status: "failed",
            error_code: Some(code.to_string()),
            error_text: Some(text.to_string()),
        }
    }

    pub fn superseded(code: &str, text: &str) -> Self {
        Self {
            status: "superseded",
            ..Self::failed(code, text)
        }
    }
}

/// End `run_id` with `end`, if it is still live. `true` when this call ended
/// it: a run ends once.
pub async fn end_run(db: &DatabaseConnection, run_id: Uuid, end: RunEnd) -> Result<bool, DbErr> {
    end_run_in(db, run_id, end).await
}

pub(crate) async fn end_run_in<C: ConnectionTrait>(
    db: &C,
    run_id: Uuid,
    end: RunEnd,
) -> Result<bool, DbErr> {
    let text: Option<String> = end.error_text.map(|t| t.chars().take(300).collect());
    let done = db
        .execute_raw(stmt(
            "UPDATE pipeline_runs SET status = $2, error_code = $3, error_text = $4, \
               finished_at = now() \
             WHERE id = $1 AND status IN ('queued', 'running')",
            vec![
                run_id.into(),
                end.status.into(),
                end.error_code.into(),
                text.into(),
            ],
        ))
        .await?;
    Ok(done.rows_affected() > 0)
}

/// One failed page attempt, as its run keeps it (`last_page_error_*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageError<'a> {
    pub code: &'a str,
    /// Already scrubbed by the page (credentials redacted); capped at 300
    /// characters when written.
    pub text: &'a str,
    pub resource: &'a str,
    /// The attempt that failed, from 1; `None` when the queue row could not
    /// be read.
    pub attempt: Option<u32>,
}

/// Keep `error` as `run_id`'s latest page error. Written for a live run, and
/// for a failed one so the page that ended it still says its attempt; a run
/// that succeeded or was superseded keeps what it had. `true` when written.
pub async fn record_page_error(
    db: &DatabaseConnection,
    run_id: Uuid,
    error: &PageError<'_>,
) -> Result<bool, DbErr> {
    let text: String = error.text.chars().take(300).collect();
    let attempt = error.attempt.map(|a| i32::try_from(a).unwrap_or(i32::MAX));
    let done = db
        .execute_raw(stmt(
            "UPDATE pipeline_runs SET last_page_error_code = $2, last_page_error_text = $3, \
               last_page_error_resource = $4, last_page_error_attempt = $5, \
               last_page_error_at = now() \
             WHERE id = $1 AND status IN ('queued', 'running', 'failed')",
            vec![
                run_id.into(),
                error.code.into(),
                text.into(),
                error.resource.into(),
                attempt.into(),
            ],
        ))
        .await?;
    Ok(done.rows_affected() > 0)
}

#[cfg(test)]
#[path = "pipeline_run_store_tests.rs"]
mod tests;
