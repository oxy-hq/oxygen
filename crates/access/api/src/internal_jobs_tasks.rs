//! `/admin/internal-jobs/tasks*` — the whole queue as a browsable list, one task's
//! debug panel (its row, its transitions, its tree), and the one thing an operator
//! can do to a live task: ask its root run to stop.
//!
//! Scope, as `internal_jobs_reach` states it: the list and its count are narrowed in
//! the query (by the same WHERE, so a page and its total cannot disagree); a task
//! named by id outside the grant answers the `task_not_found` a missing one does.

use axum::Json;
use axum::extract::{OriginalUri, Path, Query};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, FixedOffset};
use sea_orm::{DatabaseBackend, DatabaseConnection, FromQueryResult, Statement, Value};
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use super::internal_jobs::not_found_row;
use super::internal_jobs_audit::{TASK_CANCEL_REQUESTED, task_entry, task_tenant};
use super::internal_jobs_reach::deny_out_of_scope_task;
use super::internal_jobs_rows::{QueueRowDto, extract_task_type, redact_secrets};
use super::internal_jobs_task_filter::{Class, Cursor, LAST_ERROR_EXPR, TaskFilter};
use super::internal_jobs_transitions::{TransitionDto, load_transitions};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use oxy_surface_core::audit::{RequestActor, record_best_effort};
use oxy_surface_core::pagination::{self, Paged};

pub use super::internal_jobs_task_filter::TasksQuery;

const DEFAULT_LIMIT: u64 = 50;
const MAX_LIMIT: u64 = 200;
/// Most rows of a task's tree the panel shows.
const MAX_TREE: i64 = 200;

/// How many matching tasks the first page counts before it stops: the count reads at
/// most `TASK_COUNT_CAP + 1` rows, so a reply of `TASK_COUNT_CAP + 1` means "more than
/// `TASK_COUNT_CAP`". A cursor page sends no count at all.
pub const TASK_COUNT_CAP: i64 = 10_000;

/// The tenant and run context a task row is read with. LEFT joins throughout, so a
/// system job or an orphaned run still appears (with null context).
const CONTEXT_JOINS: &str = "\
    LEFT JOIN agentic_runs r ON q.run_id = r.id \
    LEFT JOIN workspaces w ON r.workspace_id = w.id \
    LEFT JOIN organizations o ON w.org_id = o.id \
    LEFT JOIN threads t ON r.thread_id = t.id \
    LEFT JOIN users u ON t.user_id = u.id ";

// The row

/// A queue row with its scheduling and tree context. The queue row's own fields are
/// flat, as on every other internal-jobs row.
#[derive(Serialize, Debug)]
pub struct TaskRowDto {
    #[serde(flatten)]
    pub row: QueueRowDto,
    pub source_type: Option<String>,
    pub available_at: DateTime<FixedOffset>,
    pub retry_attempt: i32,
    pub root_task_id: String,
    pub parent_task_id: Option<String>,
    pub last_error: Option<String>,
    /// Queued for the fleet (not a request's own `scope_owned` row), and its root run
    /// is held by a pause: no process will select it until the pause lifts.
    pub paused: bool,
}

#[derive(Debug, FromQueryResult)]
struct TaskRowRaw {
    task_id: String,
    run_id: String,
    queue_status: String,
    worker_id: Option<String>,
    claim_count: i32,
    max_claims: i32,
    last_heartbeat: Option<DateTime<FixedOffset>>,
    claimed_at: Option<DateTime<FixedOffset>>,
    created_at: DateTime<FixedOffset>,
    updated_at: DateTime<FixedOffset>,
    spec: serde_json::Value,
    workspace_id: Option<Uuid>,
    workspace_name: Option<String>,
    org_id: Option<Uuid>,
    org_name: Option<String>,
    run_status: Option<String>,
    run_error_message: Option<String>,
    originating_user_email: Option<String>,
    source_type: Option<String>,
    available_at: DateTime<FixedOffset>,
    retry_attempt: i32,
    root_task_id: String,
    parent_task_id: Option<String>,
    last_error: Option<String>,
    paused: bool,
}

impl From<TaskRowRaw> for TaskRowDto {
    fn from(r: TaskRowRaw) -> Self {
        let task_type = extract_task_type(&r.spec);
        Self {
            row: QueueRowDto {
                task_id: r.task_id,
                run_id: r.run_id,
                queue_status: r.queue_status,
                worker_id: r.worker_id,
                claim_count: r.claim_count,
                max_claims: r.max_claims,
                last_heartbeat: r.last_heartbeat,
                claimed_at: r.claimed_at,
                created_at: r.created_at,
                updated_at: r.updated_at,
                task_type,
                spec: redact_secrets(r.spec),
                workspace_id: r.workspace_id,
                workspace_name: r.workspace_name,
                org_id: r.org_id,
                org_name: r.org_name,
                run_status: r.run_status,
                run_error_message: r.run_error_message,
                originating_user_email: r.originating_user_email,
            },
            source_type: r.source_type,
            available_at: r.available_at,
            retry_attempt: r.retry_attempt,
            root_task_id: r.root_task_id,
            parent_task_id: r.parent_task_id,
            last_error: r.last_error,
            paused: r.paused,
        }
    }
}

/// The SELECT of a task row up to and including its joins. `paused` joins the root
/// run (`rr`) and asks the pause table about it, with the one predicate the claim path
/// uses (`oxy_airconductor::crud::run_is_paused_sql`).
fn task_select() -> String {
    let paused = oxy_airconductor::crud::run_is_paused_sql("rr");
    format!(
        "SELECT q.task_id, q.run_id, q.queue_status, q.worker_id, q.claim_count, \
                q.max_claims, q.last_heartbeat, q.claimed_at, q.created_at, \
                q.updated_at, q.spec, \
                r.task_status AS run_status, r.error_message AS run_error_message, \
                r.workspace_id AS workspace_id, \
                w.name AS workspace_name, w.org_id AS org_id, \
                o.name AS org_name, u.email AS originating_user_email, \
                r.source_type AS source_type, q.available_at, q.retry_attempt, \
                q.root_task_id, q.parent_task_id, {LAST_ERROR_EXPR} AS last_error, \
                (q.queue_status = 'queued' AND q.scope_owned = FALSE AND {paused}) AS paused \
         FROM agentic_task_queue q \
         {CONTEXT_JOINS} \
         LEFT JOIN agentic_runs rr ON rr.id = q.root_task_id "
    )
}

// GET /tasks

#[derive(Debug, FromQueryResult)]
struct CountRow {
    cnt: i64,
}

/// How many tasks match, up to [`TASK_COUNT_CAP`] + 1: the cap bounds the scan, so the
/// count of a huge finished window costs the same as a small one.
async fn count_tasks(
    db: &DatabaseConnection,
    where_sql: &str,
    values: Vec<Value>,
) -> Result<i64, Response> {
    let sql = format!(
        "SELECT COUNT(*) AS cnt FROM \
         (SELECT 1 FROM agentic_task_queue q {CONTEXT_JOINS} {where_sql} LIMIT {}) c",
        TASK_COUNT_CAP + 1
    );
    let row = CountRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .one(db)
    .await
    .map_err(db_err)?;
    Ok(row.map(|r| r.cnt).unwrap_or(0))
}

/// One page in the class's order (live: newest created; finished: newest updated; the
/// task id breaking a tie), `limit` rows. The WHERE already holds the keyset cursor, so
/// a row updated between two fetches moves only itself: no page shifts under a reader,
/// as an OFFSET page would. `values` holds the WHERE's parameters; the limit is bound
/// after them.
async fn fetch_page(
    db: &DatabaseConnection,
    filter: &TaskFilter,
    where_sql: &str,
    mut values: Vec<Value>,
    limit: i64,
) -> Result<Vec<TaskRowDto>, Response> {
    values.push(limit.into());
    let limit_at = values.len();
    let sql = format!(
        "{} {where_sql} ORDER BY q.{col} DESC, q.task_id DESC LIMIT ${limit_at}",
        task_select(),
        col = filter.class.sort_col()
    );
    let rows = TaskRowRaw::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
    .map_err(db_err)?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// The cursor params of the page after `last`: its sort timestamp and task id.
fn next_params(filter: &TaskFilter, last: &TaskRowDto) -> [(&'static str, String); 2] {
    let at = match filter.class {
        Class::Live => last.row.created_at,
        Class::Finished => last.row.updated_at,
    };
    [
        ("after_at", Cursor::format_at(&at)),
        ("after_id", last.row.task_id.clone()),
    ]
}

/// `GET /admin/internal-jobs/tasks`: one class of the queue (live by default, or a
/// finished window), filtered, on the console's one list contract (a bare array,
/// `Link: rel="next"` while more remain). The first page carries the capped count as
/// `x-total-count`; a page asked with a cursor carries none.
pub async fn list_tasks(
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<TasksQuery>,
) -> Result<Paged<TaskRowDto>, Response> {
    let filter = TaskFilter::parse(&q)?;
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;

    let mut values: Vec<Value> = Vec::new();
    let where_sql = filter.where_sql(&scope, &mut values);
    // The cursor is in the WHERE, but a count is asked only without one.
    let total = match filter.cursor {
        None => Some(count_tasks(&db, &where_sql, values.clone()).await?),
        Some(_) => None,
    };
    let mut rows = fetch_page(&db, &filter, &where_sql, values, limit as i64 + 1).await?;
    let more = pagination::trim_overfetch(&mut rows, limit);
    let next = rows.last().map(|last| next_params(&filter, last));
    let page = pagination::page(rows, more, &uri, next.as_ref().map_or(&[][..], |n| &n[..]));
    Ok(match total {
        Some(total) => page.with_total(total.max(0) as u64),
        None => page,
    })
}

// GET /tasks/{task_id}

#[derive(Debug, FromQueryResult)]
struct TreeRaw {
    task_id: String,
    parent_task_id: Option<String>,
    queue_status: String,
    spec: serde_json::Value,
    updated_at: DateTime<FixedOffset>,
}

/// One task of the tree the debug panel draws.
#[derive(Debug, Serialize)]
pub struct TreeNodeDto {
    pub task_id: String,
    pub parent_task_id: Option<String>,
    pub queue_status: String,
    pub task_type: Option<String>,
    pub updated_at: DateTime<FixedOffset>,
}

#[derive(Debug, Serialize)]
pub struct TaskDetailResponse {
    pub task: TaskRowDto,
    pub transitions: Vec<TransitionDto>,
    pub tree: Vec<TreeNodeDto>,
}

async fn fetch_task(db: &DatabaseConnection, task_id: &str) -> Result<TaskRowDto, Response> {
    let sql = format!("{} WHERE q.task_id = $1", task_select());
    TaskRowRaw::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        [task_id.into()],
    ))
    .one(db)
    .await
    .map_err(db_err)?
    .map(Into::into)
    .ok_or_else(not_found_row)
}

/// The tasks sharing `root_task_id`, the root first, then by id.
async fn fetch_tree(
    db: &DatabaseConnection,
    root_task_id: &str,
) -> Result<Vec<TreeNodeDto>, Response> {
    let rows = TreeRaw::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT task_id, parent_task_id, queue_status, spec, updated_at \
         FROM agentic_task_queue \
         WHERE root_task_id = $1 \
         ORDER BY (task_id = root_task_id) DESC, task_id \
         LIMIT $2",
        [root_task_id.into(), MAX_TREE.into()],
    ))
    .all(db)
    .await
    .map_err(db_err)?;
    Ok(rows
        .into_iter()
        .map(|r| TreeNodeDto {
            task_type: extract_task_type(&r.spec),
            task_id: r.task_id,
            parent_task_id: r.parent_task_id,
            queue_status: r.queue_status,
            updated_at: r.updated_at,
        })
        .collect())
}

pub async fn get_task(
    scope: AdminScope,
    Path(task_id): Path<String>,
) -> Result<Json<TaskDetailResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    deny_out_of_scope_task(&db, &scope, &task_id).await?;
    let task = fetch_task(&db, &task_id).await?;
    let transitions = load_transitions(&db, &task_id).await.map_err(db_err)?;
    let tree = fetch_tree(&db, &task.root_task_id).await?;
    Ok(Json(TaskDetailResponse {
        task,
        transitions,
        tree,
    }))
}

// POST /tasks/{task_id}/cancel

#[derive(Debug, Serialize)]
pub struct CancelTaskResponse {
    /// The root run the cancel was requested on.
    pub run_id: String,
    /// The run was closed here, because nothing was driving it. `false` means a
    /// driver holds it and will turn the flag into a `cancelled` itself.
    pub closed: bool,
}

#[derive(Debug, FromQueryResult)]
struct CancelTarget {
    queue_status: String,
    root_task_id: String,
}

async fn cancel_target(db: &DatabaseConnection, task_id: &str) -> Result<CancelTarget, Response> {
    CancelTarget::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT queue_status, root_task_id FROM agentic_task_queue WHERE task_id = $1",
        [task_id.into()],
    ))
    .one(db)
    .await
    .map_err(db_err)?
    .ok_or_else(not_found_row)
}

/// Stop the task's ROOT run, as the workspace's cancel route does minus its in-memory
/// fast path: set the DB-observable flag every driver polls, then close the run here
/// when nothing is driving it.
pub async fn cancel_task(
    scope: AdminScope,
    actor: RequestActor,
    Path(task_id): Path<String>,
) -> Result<Json<CancelTaskResponse>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    deny_out_of_scope_task(&db, &scope, &task_id).await?;
    let target = cancel_target(&db, &task_id).await?;
    if !matches!(target.queue_status.as_str(), "queued" | "claimed") {
        return Err(error_body(
            StatusCode::CONFLICT,
            "not_live",
            Some(format!(
                "Task is in queue_status='{}', only a queued or claimed task can be cancelled.",
                target.queue_status
            )),
        ));
    }
    let run_id = target.root_task_id;
    agentic_runtime::crud::request_cancel(&db, &run_id)
        .await
        .map_err(db_err)?;
    let closed = agentic_runtime::queued_answer::close_if_undriven(
        &db,
        &oxy_airconductor::task_queue::DurableTaskQueue,
        &run_id,
        "cancelled by staff",
    )
    .await
    .map_err(db_err)?;

    let tenant = task_tenant(&db, &task_id).await;
    let entry = task_entry(&actor, TASK_CANCEL_REQUESTED, &task_id, &tenant).metadata(json!({
        "run_id": run_id,
        "closed": closed,
        "queue_status": target.queue_status,
    }));
    record_best_effort(&db, entry).await;
    Ok(Json(CancelTaskResponse { run_id, closed }))
}
