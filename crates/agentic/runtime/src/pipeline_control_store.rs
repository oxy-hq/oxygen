//! An app pipeline's control runs and its stall sweeper
//! (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §8.1, §11.10,
//! phase 2d).
//!
//! **Control runs.** A reset or a rewind is a `pipeline_runs` row of kind
//! `reset` or `rewind` and one `pipeline_control` task in the pipeline's
//! concurrency group, created in one transaction ([`start_control_run`]), so
//! it runs only when no page of the pipeline is in flight. At most one is
//! live per pipeline: the partial unique index
//! `pipeline_runs_one_live_control` backs the check, so of two requests sent
//! together one is queued and the other is refused. The row is the
//! request; the task names it by id (`PipelineControlTask::request_id` is the
//! row's id). What the request asks rides columns the table already has:
//!
//! - `epochs_at_start`: the resources it names (a rewind's; every declared
//!   resource for a reset), with their epochs when it was asked;
//! - `resume_cursor`: a rewind's target cursor (JSON `null` clears it);
//! - `rows_by_table`, once it ran: a reset's dropped tables, each at 0.
//!
//! The task's Postgres commit ([`finish_control_in`]) supersedes every live
//! incremental or backfill run of the pipeline and ends the control row, on
//! the transaction that moves the epochs. A superseded run's queued page is
//! not cancelled: it reads its run, finds it no longer live and ends
//! `superseded` without loading (§5.2 step 1). No queue API lists the live
//! tasks under a key prefix, and the page refuses itself anyway.
//!
//! **The stall sweeper** (§11.10). A live incremental or backfill run that has
//! made no progress for [`STALL_AFTER_SECS`] and has no live page task under
//! its key prefix has stalled: its last page dead-lettered or was cancelled,
//! or a crash fell between the page's commit and its end-of-run step. A page
//! in retry backoff or under a hold is still `queued`, so it counts as live.
//! [`sweep_one`] then, in one transaction:
//!
//! - supersedes it when its current resource's epoch moved (a reset or rewind
//!   overtook it);
//! - fails it (`stalled`) when the sweeper already queued a page for it and
//!   nothing committed since;
//! - otherwise queues the next page from the saved position and stamps
//!   `swept_at`. The page's key makes a second enqueue join. For a run whose
//!   every resource is done, that page runs the end-of-run step.
//!
//! The note asks the sweeper to tell a dead-lettered page from a cancelled
//! one. No index finds a terminal queue row by key, so it queues the page
//! once more instead, and fails the run when that page stalls too.

use std::collections::BTreeMap;

use agentic_core::pipeline_task::{
    PIPELINE_CONTROL_KIND, PipelineControlAction, PipelineControlTask, PipelinePageTask,
};
use agentic_core::task_queue::TaskQueue;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, DbErr, TransactionTrait};
use uuid::Uuid;

use crate::migration::LIVE_CONTROL_PREDICATE;
use crate::pipeline_run_store::{
    PageSeed, RUN_COLUMNS, RootSeed, RunEnd, RunRow, db_err, end_run_in, read_epochs, run_row,
    seed_page_in, seed_root_in, stmt,
};

/// A run idle this long with no live page has stalled (§11.10, "10 minutes,
/// my call"). Longer than a page's longest retry backoff (2 minutes).
pub const STALL_AFTER_SECS: i64 = 600;

/// How many stalled runs, and how many lost requests, one sweep settles. Runs
/// it skips because their page is still live do not count.
pub const SWEEP_BATCH: i64 = 50;

/// A reset or rewind request (module docs).
pub struct NewControl<'a> {
    pub workspace_id: Uuid,
    pub app_id: Uuid,
    pub environment: &'a str,
    pub pipeline: &'a str,
    pub action: PipelineControlAction,
    pub trigger: &'a str,
    /// The resources it names: a rewind's, or every declared one.
    pub resources: &'a [String],
    /// A rewind's target cursor; `None` clears the cursor.
    pub cursor: Option<&'a serde_json::Value>,
    pub source_function: &'a str,
}

/// What [`start_control_run`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlStart {
    /// The row was created and its task queued.
    Queued(Uuid),
    /// A reset or rewind of the pipeline is already live; nothing was
    /// created.
    Busy(Uuid),
}

fn kind_of(action: PipelineControlAction) -> &'static str {
    match action {
        PipelineControlAction::Reset => "reset",
        PipelineControlAction::Rewind => "rewind",
    }
}

/// The pipeline's live reset or rewind, locked.
async fn live_control(
    txn: &DatabaseTransaction,
    new: &NewControl<'_>,
) -> Result<Option<Uuid>, DbErr> {
    let sql = format!(
        "SELECT id FROM pipeline_runs \
          WHERE app_id = $1 AND environment = $2 AND pipeline = $3 \
            AND {LIVE_CONTROL_PREDICATE} \
          LIMIT 1 FOR UPDATE"
    );
    let row = txn
        .query_one_raw(stmt(
            &sql,
            vec![
                new.app_id.into(),
                new.environment.into(),
                new.pipeline.into(),
            ],
        ))
        .await?;
    row.map(|r| r.try_get("", "id")).transpose()
}

/// Create the control row and queue its task, in one transaction, unless a
/// control run of the pipeline is already live. The partial unique index
/// `pipeline_runs_one_live_control` keeps that rule when two requests race.
pub async fn start_control_run(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    new: NewControl<'_>,
) -> Result<ControlStart, DbErr> {
    let txn = db.begin().await?;
    if let Some(live) = live_control(&txn, &new).await? {
        txn.rollback().await?;
        return Ok(ControlStart::Busy(live));
    }
    let epochs = read_epochs(
        &txn,
        new.workspace_id,
        (new.app_id, new.environment, new.pipeline),
        new.resources,
    )
    .await?;
    let run_id = Uuid::new_v4();
    let cursor = new.cursor.cloned().unwrap_or(serde_json::Value::Null);
    // Two requests sent together both find no live row above; the index
    // lets one insert, and the other waits for it and inserts nothing.
    let sql = format!(
        "INSERT INTO pipeline_runs \
           (id, workspace_id, app_id, environment, pipeline, kind, trigger, status, \
            epochs_at_start, resume_cursor) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'queued', $8, $9) \
         ON CONFLICT (app_id, environment, pipeline) WHERE {LIVE_CONTROL_PREDICATE} DO NOTHING"
    );
    let inserted = txn
        .execute_raw(stmt(
            &sql,
            vec![
                run_id.into(),
                new.workspace_id.into(),
                new.app_id.into(),
                new.environment.into(),
                new.pipeline.into(),
                kind_of(new.action).into(),
                new.trigger.into(),
                serde_json::to_value(&epochs).map_err(db_err)?.into(),
                cursor.into(),
            ],
        ))
        .await?;
    if inserted.rows_affected() == 0 {
        // The other request committed first; this statement sees its row.
        let live = live_control(&txn, &new).await?;
        txn.rollback().await?;
        return live.map(ControlStart::Busy).ok_or_else(|| {
            DbErr::Custom("a concurrent control request ended before it could be read".into())
        });
    }
    let task = PipelineControlTask {
        app_id: new.app_id,
        env: new.environment.to_string(),
        pipeline: new.pipeline.to_string(),
        action: new.action,
        request_id: run_id,
    };
    let root = RootSeed {
        workspace_id: new.workspace_id,
        source_function: new.source_function,
        pipeline: (new.app_id, new.environment, new.pipeline),
        kind: PIPELINE_CONTROL_KIND,
        spec: task.spec(),
        key: task.dedupe_key(),
        metadata: serde_json::json!({
            "trigger": "pipeline",
            "pipeline": new.pipeline,
            "pipeline_run_id": run_id,
            "control": kind_of(new.action),
        }),
    };
    let _ = seed_root_in(&txn, queue, root).await?;
    txn.commit().await?;
    Ok(ControlStart::Queued(run_id))
}

/// A control row, as its task reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlRequest {
    pub run: RunRow,
    /// The resources it names, in name order.
    pub resources: Vec<String>,
    /// A rewind's target cursor; `None` clears it.
    pub cursor: Option<serde_json::Value>,
}

/// The control row `run_id`, if it is one.
pub async fn read_control<C: ConnectionTrait>(
    db: &C,
    run_id: Uuid,
) -> Result<Option<ControlRequest>, DbErr> {
    let sql = format!(
        "SELECT {RUN_COLUMNS}, resume_cursor FROM pipeline_runs \
          WHERE id = $1 AND kind IN ('reset', 'rewind')"
    );
    let Some(row) = db.query_one_raw(stmt(&sql, vec![run_id.into()])).await? else {
        return Ok(None);
    };
    let run = run_row(&row)?;
    let cursor: Option<serde_json::Value> = row.try_get("", "resume_cursor")?;
    Ok(Some(ControlRequest {
        resources: run.epochs_at_start.keys().cloned().collect(),
        cursor: cursor.filter(|c| !c.is_null()),
        run,
    }))
}

/// Mark the control row running (its first attempt started).
pub async fn start_control(db: &DatabaseConnection, run_id: Uuid) -> Result<(), DbErr> {
    db.execute_raw(stmt(
        "UPDATE pipeline_runs SET status = 'running', started_at = coalesce(started_at, now()) \
          WHERE id = $1 AND status IN ('queued', 'running')",
        vec![run_id.into()],
    ))
    .await?;
    Ok(())
}

/// The control task's Postgres commit, beside the epoch writes on `txn`:
/// supersede every live incremental or backfill run of the pipeline, and end
/// the control row `succeeded` with `dropped` (a reset's tables) in its
/// `rows_by_table`. `None` when the row was no longer live: the caller rolls
/// back, an earlier attempt finished it.
pub async fn finish_control_in(
    txn: &DatabaseTransaction,
    request: &ControlRequest,
    dropped: &[String],
) -> Result<Option<Vec<Uuid>>, DbErr> {
    let run = &request.run;
    let tables: BTreeMap<&str, i64> = dropped.iter().map(|t| (t.as_str(), 0)).collect();
    let ended = txn
        .execute_raw(stmt(
            "UPDATE pipeline_runs SET status = 'succeeded', rows_by_table = $2, \
               started_at = coalesce(started_at, now()), finished_at = now() \
             WHERE id = $1 AND status IN ('queued', 'running')",
            vec![
                run.id.into(),
                serde_json::to_value(&tables).map_err(db_err)?.into(),
            ],
        ))
        .await?;
    if ended.rows_affected() == 0 {
        return Ok(None);
    }
    let text = format!("a {} of the pipeline overtook the run", run.kind);
    let rows = txn
        .query_all_raw(stmt(
            "UPDATE pipeline_runs SET status = 'superseded', error_code = $4, error_text = $5, \
               finished_at = now() \
             WHERE app_id = $1 AND environment = $2 AND pipeline = $3 \
               AND kind IN ('incremental', 'backfill') AND status IN ('queued', 'running') \
             RETURNING id",
            vec![
                run.app_id.into(),
                run.environment.clone().into(),
                run.pipeline.clone().into(),
                run.kind.clone().into(),
                text.into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|r| r.try_get("", "id"))
        .collect::<Result<Vec<Uuid>, _>>()
        .map(Some)
}

/// End a control row that cannot run (`failed`), once.
pub async fn fail_control(
    db: &DatabaseConnection,
    run_id: Uuid,
    code: &str,
    text: &str,
) -> Result<bool, DbErr> {
    end_run_in(db, run_id, RunEnd::failed(code, text)).await
}

/// A run the sweeper found stalled.
#[derive(Debug, Clone, PartialEq)]
pub struct StalledRun {
    pub run: RunRow,
    /// The sweeper already queued a page for it, and nothing committed since.
    pub swept_since_progress: bool,
}

/// Where the next page of sweep candidates starts: just past the last row
/// read, kept or not. `None`: the first page.
type Keyset = Option<(chrono::DateTime<chrono::Utc>, Uuid)>;

/// The keyset condition every candidate query ends with: `$3`, `$4` are the
/// last row's `created_at` and `id`, null on the first page.
const PAST_KEYSET_SQL: &str =
    "($3::timestamptz IS NULL OR (created_at, id) > ($3::timestamptz, $4::uuid))";

/// The candidates `sql` selects, read page by page in `(created_at, id)`
/// order. `LIMIT` caps each page, not what the caller keeps: a run held by an
/// app hold or a function pause is live, the caller skips it, and however many
/// such runs there are they cannot fill the batch and hide a later one that
/// really stalled. Each pipeline has at most one live run of each kind and
/// one live request, so the pages end.
struct Candidates<'a> {
    db: &'a DatabaseConnection,
    sql: &'a str,
    limit: i64,
    after: Keyset,
    done: bool,
}

impl<'a> Candidates<'a> {
    fn new(db: &'a DatabaseConnection, sql: &'a str, limit: i64) -> Self {
        Self {
            db,
            sql,
            limit,
            after: None,
            done: limit <= 0,
        }
    }

    /// The next page, or `None` once the rows ran out.
    async fn next_page(&mut self) -> Result<Option<Vec<sea_orm::QueryResult>>, DbErr> {
        if self.done {
            return Ok(None);
        }
        let values = vec![
            STALL_AFTER_SECS.into(),
            self.limit.into(),
            self.after.map(|a| a.0).into(),
            self.after.map(|a| a.1).into(),
        ];
        let rows = self.db.query_all_raw(stmt(self.sql, values)).await?;
        self.done = i64::try_from(rows.len()).unwrap_or(i64::MAX) < self.limit;
        if let Some(last) = rows.last() {
            self.after = Some((last.try_get("", "created_at")?, last.try_get("", "id")?));
        }
        Ok(Some(rows))
    }

    fn full<T>(&self, kept: &[T]) -> bool {
        i64::try_from(kept.len()).unwrap_or(i64::MAX) >= self.limit
    }
}

/// Live incremental and backfill runs idle past [`STALL_AFTER_SECS`] with no
/// live page task: their last progress is the newest of their start, their
/// newest committed page and the sweeper's last enqueue. Up to `limit`,
/// oldest first, past any number of runs whose page is still live
/// ([`Candidates`]).
pub async fn stalled_runs(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    limit: i64,
) -> Result<Vec<StalledRun>, DbErr> {
    let sql = format!(
        "SELECT {RUN_COLUMNS}, created_at, \
                swept_at IS NOT NULL AND swept_at >= progress AS swept_since \
           FROM (SELECT r.*, greatest(coalesce(r.started_at, r.created_at), \
                   (SELECT max(p.finished_at) FROM pipeline_pages p WHERE p.run_id = r.id)) \
                   AS progress \
                   FROM pipeline_runs r \
                  WHERE r.status IN ('queued', 'running') \
                    AND r.kind IN ('incremental', 'backfill')) pipeline_runs \
          WHERE greatest(progress, swept_at) < now() - make_interval(secs => $1) \
            AND {PAST_KEYSET_SQL} \
          ORDER BY created_at, id LIMIT $2"
    );
    // The queue port counts on a transaction; this one only reads.
    let read = db.begin().await?;
    let mut pages = Candidates::new(db, &sql, limit);
    let mut stalled = Vec::new();
    while let Some(rows) = pages.next_page().await? {
        for row in &rows {
            if pages.full(&stalled) {
                break;
            }
            let run = run_row(row)?;
            let scope =
                PipelinePageTask::run_scope(run.app_id, &run.environment, &run.pipeline, run.id);
            if queue
                .count_live_under(&read, &scope)
                .await
                .map_err(db_err)?
                > 0
            {
                continue;
            }
            stalled.push(StalledRun {
                swept_since_progress: row.try_get("", "swept_since")?,
                run,
            });
        }
        if pages.full(&stalled) {
            break;
        }
    }
    read.rollback().await?;
    Ok(stalled)
}

/// End every reset or rewind request idle past the threshold with no live
/// task: its task dead-lettered (retries spent) or was cancelled, so nothing
/// else ends it, and a live request refuses the next one
/// (`control_in_progress`). The state rows are as the task left them: a
/// fence it raised and a Postgres epoch it did not write are reconciled by
/// the next reset or rewind, which adopts the fence's epoch. The ids ended.
///
/// The query's predicate is `pipeline_runs_one_live_control`'s, so it reads
/// the live requests only, and it pages past requests whose task is still
/// live (waiting behind a held group) as [`stalled_runs`] does.
pub async fn end_lost_controls(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    limit: i64,
) -> Result<Vec<Uuid>, DbErr> {
    let sql = format!(
        "SELECT {RUN_COLUMNS}, created_at FROM pipeline_runs \
          WHERE {LIVE_CONTROL_PREDICATE} \
            AND greatest(coalesce(started_at, created_at), swept_at) \
                < now() - make_interval(secs => $1) \
            AND {PAST_KEYSET_SQL} \
          ORDER BY created_at, id LIMIT $2"
    );
    let mut pages = Candidates::new(db, &sql, limit);
    let mut ended = Vec::new();
    while let Some(rows) = pages.next_page().await? {
        for row in &rows {
            if pages.full(&ended) {
                return Ok(ended);
            }
            let run = run_row(row)?;
            if end_if_lost(db, queue, &run).await? {
                ended.push(run.id);
            }
        }
    }
    Ok(ended)
}

/// End request `run` `failed` (`control_lost`) when no task is live under it.
async fn end_if_lost(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    run: &RunRow,
) -> Result<bool, DbErr> {
    let txn = db.begin().await?;
    let key =
        PipelineControlTask::request_scope(run.app_id, &run.environment, &run.pipeline, run.id);
    let lost = queue.count_live_under(&txn, &key).await.map_err(db_err)? == 0;
    if lost {
        let end = RunEnd::failed(
            "control_lost",
            "the request's task ended without finishing it (retries spent or cancelled)",
        );
        end_run_in(&txn, run.id, end).await?;
    }
    txn.commit().await?;
    Ok(lost)
}

/// What [`sweep_one`] did with a stalled run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Swept {
    /// A reset or rewind overtook it.
    Superseded,
    /// Its build no longer runs the pipeline, or the page queued last time
    /// stalled too.
    Failed(&'static str),
    /// Its next page is queued (or joined a live one).
    Requeued,
    /// It was no longer live.
    Gone,
}

/// Where a stalled run's pipeline is now: its source function and its
/// resources in run order, from the build the environment serves. `None`:
/// the build no longer runs it.
pub struct SweepSource<'a> {
    pub source_function: &'a str,
    pub order: &'a [String],
}

/// Settle one stalled run (module docs), in one transaction.
pub async fn sweep_one(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    stalled: &StalledRun,
    source: Option<SweepSource<'_>>,
) -> Result<Swept, DbErr> {
    let run = &stalled.run;
    let txn = db.begin().await?;
    let live = txn
        .query_one_raw(stmt(
            "SELECT 1 AS one FROM pipeline_runs WHERE id = $1 \
               AND status IN ('queued', 'running') FOR UPDATE",
            vec![run.id.into()],
        ))
        .await?;
    if live.is_none() {
        txn.rollback().await?;
        return Ok(Swept::Gone);
    }
    let swept = settle(&txn, queue, stalled, source).await?;
    txn.commit().await?;
    Ok(swept)
}

async fn settle(
    txn: &DatabaseTransaction,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    stalled: &StalledRun,
    source: Option<SweepSource<'_>>,
) -> Result<Swept, DbErr> {
    let run = &stalled.run;
    let Some(source) = source else {
        let end = RunEnd::failed(
            "pipeline_not_in_build",
            "the environment's build no longer runs this pipeline",
        );
        end_run_in(txn, run.id, end).await?;
        return Ok(Swept::Failed("pipeline_not_in_build"));
    };
    let resource = run
        .current_resource
        .clone()
        .or_else(|| source.order.last().cloned())
        .unwrap_or_default();
    let started_at = run.epochs_at_start.get(&resource).copied().unwrap_or(0);
    let now = read_epochs(
        txn,
        run.workspace_id,
        (run.app_id, &run.environment, &run.pipeline),
        std::slice::from_ref(&resource),
    )
    .await?;
    if now.get(&resource).copied().unwrap_or(0) != started_at {
        let end = RunEnd::superseded("epoch_moved", "a reset or rewind overtook the stalled run");
        end_run_in(txn, run.id, end).await?;
        return Ok(Swept::Superseded);
    }
    if stalled.swept_since_progress {
        let end = RunEnd::failed(
            "stalled",
            "the run's page stalled again after the sweeper queued it once more",
        );
        end_run_in(txn, run.id, end).await?;
        return Ok(Swept::Failed("stalled"));
    }
    requeue(txn, queue, (run, &source), (resource, started_at)).await
}

/// Queue a stalled run's next page once more, and record the sweep.
async fn requeue(
    txn: &DatabaseTransaction,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    (run, source): (&RunRow, &SweepSource<'_>),
    (resource, epoch): (String, i64),
) -> Result<Swept, DbErr> {
    let task = PipelinePageTask {
        app_id: run.app_id,
        env: run.environment.clone(),
        pipeline: run.pipeline.clone(),
        run_id: run.id,
        resource,
        chunk: u32::try_from(run.current_chunk.unwrap_or(0)).unwrap_or(0),
        page_seq: u32::try_from(run.current_page_seq).unwrap_or(0) + 1,
        epoch,
    };
    let seed = PageSeed {
        workspace_id: run.workspace_id,
        source_function: source.source_function,
        task: &task,
    };
    let _ = seed_page_in(txn, queue, seed).await?;
    txn.execute_raw(stmt(
        "UPDATE pipeline_runs SET swept_at = now() WHERE id = $1",
        vec![run.id.into()],
    ))
    .await?;
    Ok(Swept::Requeued)
}

/// What [`delete_app_pipelines_in`] removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AppPipelinesDeleted {
    pub state_rows: u64,
    pub runs: u64,
    pub schedules: u64,
}

/// Remove every pipeline row of app `app_id`, in every environment, on the
/// transaction that deletes the app: its resources' state rows
/// (`app:<app_id>/…` in its workspace), its runs (their pages cascade) and
/// its `pipeline` cron rows (`<app_id>/…`). Its queued page and control tasks
/// find their run gone and end without loading.
///
/// The app's Airhouse schema, and the fence tables in it, are not touched:
/// an app delete does not drop `ctx.airhouse` data. A new app that reuses the
/// slug starts at epoch 0 under a fence an old reset may have raised, and its
/// pages are refused as superseded until a reset of the new pipeline raises
/// the fence past it.
pub async fn delete_app_pipelines_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    app_id: Uuid,
) -> Result<AppPipelinesDeleted, DbErr> {
    delete_pipelines_in(db, workspace_id, app_id, None).await
}

/// Remove the pipeline rows of one environment of app `app_id`: a sandbox
/// teardown's, which drops the environment's Airhouse schema (tables and
/// fences). A state row left behind would carry its cursor and epoch over an
/// empty schema into a sandbox created again under the same name. Its cron
/// rows go with the environment's schedules (`retire_environment`).
pub async fn delete_environment_pipelines_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    app_id: Uuid,
    environment: &str,
) -> Result<AppPipelinesDeleted, DbErr> {
    delete_pipelines_in(db, workspace_id, app_id, Some(environment)).await
}

async fn delete_pipelines_in<C: ConnectionTrait>(
    db: &C,
    workspace_id: Uuid,
    app_id: Uuid,
    environment: Option<&str>,
) -> Result<AppPipelinesDeleted, DbErr> {
    let state = match environment {
        Some(env) => format!(
            "{}{app_id}/{env}/",
            agentic_core::pipeline_task::APP_PIPELINE_STATE_PREFIX
        ),
        None => format!(
            "{}{app_id}/",
            agentic_core::pipeline_task::APP_PIPELINE_STATE_PREFIX
        ),
    };
    let state_rows = db
        .execute_raw(stmt(
            "DELETE FROM airway_workspace_pipeline_state \
              WHERE workspace_id = $1 AND starts_with(pipeline_name, $2)",
            vec![workspace_id.into(), state.into()],
        ))
        .await?
        .rows_affected();
    let runs = db
        .execute_raw(stmt(
            "DELETE FROM pipeline_runs \
              WHERE app_id = $1 AND ($2::text IS NULL OR environment = $2)",
            vec![app_id.into(), environment.map(str::to_string).into()],
        ))
        .await?
        .rows_affected();
    if environment.is_some() {
        return Ok(AppPipelinesDeleted {
            state_rows,
            runs,
            schedules: 0,
        });
    }
    let schedules = db
        .execute_raw(stmt(
            "DELETE FROM agentic_schedules \
              WHERE target_kind = $1 AND starts_with(target_ref, $2)",
            vec![
                crate::pipeline_schedule::PIPELINE_TARGET_KIND.into(),
                format!("{app_id}/").into(),
            ],
        ))
        .await?
        .rows_affected();
    Ok(AppPipelinesDeleted {
        state_rows,
        runs,
        schedules,
    })
}
