//! `/api/admin/isolation` — read-only monitoring of the isolated runs: the
//! Claude CLI task (`isolation_agent`) and the probe (`isolation_probe`).
//!
//! * `GET /isolation/runs` lists them newest first, each with what its executor
//!   reported (backend, environment, acquire and release timings, exit) and its
//!   model calls, on the console's list contract (`oxy_surface_core::pagination`):
//!   a bare array, `Link: rel="next"` and `x-total-count`. `kind` and `status`
//!   narrow it.
//! * `GET /isolation/summary` counts a window (`days`, 1–90, default 7): runs
//!   by outcome, the acquire's p50 and p95, and the model calls.
//!
//! Both read `agentic_runs`: the coordinator keeps a task's outcome metadata in
//! `task_metadata`, which is where the executors' reports land. A `Done` run's
//! comes with its outcome; a run that reached a sandbox and then failed records
//! its own first (oxy-server's `isolation_reports`, since `TaskOutcome::Failed`
//! is a message), so a failed run shows its sandbox, timings and exit too. A run
//! that never got a sandbox (flag off, a refused acquire) has none. Model calls
//! come from the proxy's per-run tally (`isolation_run_tokens`, kept as long as
//! the runs: 90 days), so the failed runs' calls, refused ones included, are
//! counted. `idx_agentic_runs_isolated`
//! (agentic-runtime's `AddIsolatedRunsIndex`) keeps both reads off the rest of
//! the table. An agent run that finds no environment goes back on the queue
//! (30 s at a time, up to 10 minutes) before the queue fails it; a probe's
//! refused acquire fails it at once, with the refusal as the run's error. Pool health (warm sandboxes ready) lives in
//! Kubernetes, which the serve pods cannot read; it is alerted on instead.
//!
//! **Narrowed by the caller's grant scope, in the query**, as the Explorer is:
//! a bounded grant adds `w.org_id = ANY(<its orgs>)` ahead of `LIMIT` and inside
//! the `COUNT(*) OVER()` window, so neither a page, its total nor a summary
//! counts a run of an org the grant does not name.

use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, FixedOffset};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err, error_body};
use oxy_surface_core::pagination::{self, Paged};
use sea_orm::{DatabaseBackend, FromQueryResult, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use agentic_runtime::migration::ISOLATED_RUNS_PREDICATE;

use crate::isolation_agent::ISOLATION_AGENT_KIND;
use crate::isolation_probe::ISOLATION_PROBE_KIND;

/// The run kinds this surface reads, and nothing else.
pub const KINDS: [&str; 2] = [ISOLATION_AGENT_KIND, ISOLATION_PROBE_KIND];

const DEFAULT_DAYS: u32 = 7;
const MAX_DAYS: u32 = 90;

pub fn router() -> Router {
    Router::new()
        .route("/runs", get(list_runs))
        .route("/summary", get(summary))
}

#[derive(Deserialize, Default)]
pub struct RunsQuery {
    pub kind: Option<String>,
    pub status: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

#[derive(Deserialize, Default)]
pub struct SummaryQuery {
    pub days: Option<u32>,
}

/// One isolated run, with the report's numbers lifted out of `task_metadata`.
/// A run still queued or running has no report yet: those fields are null.
#[derive(Serialize, Debug, FromQueryResult)]
pub struct IsolationRunRow {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub error_message: Option<String>,
    pub created_at: DateTime<FixedOffset>,
    pub updated_at: DateTime<FixedOffset>,
    pub workspace_id: Uuid,
    pub workspace_name: Option<String>,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    pub org_slug: Option<String>,
    pub backend: Option<String>,
    pub env_id: Option<String>,
    pub acquire_ms: Option<f64>,
    pub release_ms: Option<f64>,
    pub release_error: Option<String>,
    pub exit_kind: Option<String>,
    pub exit_code: Option<i64>,
    pub model_calls: Option<i64>,
    pub failed_model_calls: Option<i64>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    #[serde(skip)]
    pub total_count: i64,
}

/// A window's numbers. `acquire_*_ms` are null when no run in it reported an
/// acquire: "not measured", which the page draws as a dash, never 0.
#[derive(Serialize, Debug, PartialEq, FromQueryResult)]
pub struct IsolationSummary {
    pub days: i32,
    pub runs: i64,
    pub done: i64,
    pub failed: i64,
    pub in_flight: i64,
    pub acquire_p50_ms: Option<f64>,
    pub acquire_p95_ms: Option<f64>,
    pub model_calls: i64,
    pub failed_model_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// `kind` must name one of [`KINDS`]; empty means all of them. Anything else is
/// a 400, not an empty page: a typo should not read as "no runs".
pub(crate) fn kind_filter(kind: Option<&str>) -> Result<Vec<String>, Response> {
    match kind.unwrap_or("") {
        "" => Ok(KINDS.iter().map(|k| k.to_string()).collect()),
        k if KINDS.contains(&k) => Ok(vec![k.to_string()]),
        _ => Err(error_body(
            StatusCode::BAD_REQUEST,
            "invalid_kind",
            Some(format!("kind is one of {}", KINDS.join(", "))),
        )),
    }
}

/// The summary's window: 1 to [`MAX_DAYS`] days, [`DEFAULT_DAYS`] when unset.
pub(crate) fn window_days(days: Option<u32>) -> Result<i32, Response> {
    match days.unwrap_or(DEFAULT_DAYS) {
        d @ 1..=MAX_DAYS => Ok(d as i32),
        _ => Err(error_body(
            StatusCode::BAD_REQUEST,
            "invalid_days",
            Some(format!("days is 1 to {MAX_DAYS}")),
        )),
    }
}

pub(crate) struct Pagination {
    pub page: u64,
    pub limit: i64,
    pub offset: i64,
}

/// 1-indexed page, 1–100 rows (default 50); the offset saturates.
pub(crate) fn paginate(page: Option<u64>, page_size: Option<u64>) -> Pagination {
    let page = page.unwrap_or(1).max(1);
    let limit = page_size.unwrap_or(50).clamp(1, 100) as i64;
    let offset = (page - 1).saturating_mul(limit as u64).min(i64::MAX as u64) as i64;
    Pagination {
        page,
        limit,
        offset,
    }
}

/// A JSON number in `task_metadata`, as float8, or NULL when the key is absent
/// or not a number (a run with no report yet, or a report of another shape).
fn num(path: &str) -> String {
    format!(
        "CASE WHEN jsonb_typeof(ar.task_metadata #> '{{{path}}}') = 'number' \
              THEN (ar.task_metadata #>> '{{{path}}}')::float8 END"
    )
}

/// The run's model calls, from the proxy's own per-run tally
/// (`isolation_run_tokens`), not the executor's report: a run that failed has no
/// report, and a run the provider refused is exactly one that fails. A run that
/// never minted a token (the probe) sums to NULL.
const TOKENS_JOIN: &str = "LEFT JOIN LATERAL ( \
       SELECT sum(t.calls)::int8 AS calls, sum(t.failed_calls)::int8 AS failed_calls, \
              sum(t.input_tokens)::int8 AS input_tokens, \
              sum(t.output_tokens)::int8 AS output_tokens \
       FROM isolation_run_tokens t WHERE t.run_id = ar.id) tk ON true";

/// The list's statement. `$1` = kinds, `$2` = status ('' = any), `$3` = limit,
/// `$4` = offset, then `in_scope`'s array. The literal kinds predicate is what
/// lets the planner use `idx_agentic_runs_isolated`; `= ANY($1)` narrows it.
pub fn list_sql(in_scope: &str) -> String {
    format!(
        "SELECT ar.id AS id, ar.source_type AS kind, ar.task_status AS status, \
                left(ar.error_message, 2000) AS error_message, \
                ar.created_at AS created_at, ar.updated_at AS updated_at, \
                ar.workspace_id AS workspace_id, w.name AS workspace_name, \
                w.org_id AS org_id, o.name AS org_name, o.slug AS org_slug, \
                ar.task_metadata ->> 'backend' AS backend, \
                ar.task_metadata ->> 'env_id' AS env_id, \
                {acquire} AS acquire_ms, {release} AS release_ms, \
                nullif(ar.task_metadata ->> 'release_error', '') AS release_error, \
                ar.task_metadata #>> '{{exit,kind}}' AS exit_kind, \
                ({exit_code})::int8 AS exit_code, \
                tk.calls AS model_calls, tk.failed_calls AS failed_model_calls, \
                tk.input_tokens AS input_tokens, tk.output_tokens AS output_tokens, \
                COUNT(*) OVER() AS total_count \
         FROM agentic_runs ar \
         LEFT JOIN workspaces w ON ar.workspace_id = w.id \
         LEFT JOIN organizations o ON w.org_id = o.id \
         {TOKENS_JOIN} \
         WHERE ar.{ISOLATED_RUNS_PREDICATE} AND ar.source_type = ANY($1) \
           AND ($2 = '' OR ar.task_status = $2){in_scope} \
         ORDER BY ar.created_at DESC, ar.id DESC \
         LIMIT $3 OFFSET $4",
        acquire = num("acquire_ms"),
        release = num("release_ms"),
        exit_code = num("exit,code"),
    )
}

/// The summary's statement. `$1` = days, then `in_scope`'s array. Acquire
/// percentiles are over the runs that reported one: a failed run reports none.
pub fn summary_sql(in_scope: &str) -> String {
    format!(
        "SELECT $1::int4 AS days, \
                COUNT(*) AS runs, \
                COUNT(*) FILTER (WHERE ar.task_status = 'done') AS done, \
                COUNT(*) FILTER (WHERE ar.task_status IN ('failed', 'dead')) AS failed, \
                COUNT(*) FILTER (WHERE ar.task_status NOT IN ('done', 'failed', 'dead', 'cancelled')) \
                    AS in_flight, \
                percentile_cont(0.5) WITHIN GROUP (ORDER BY {acquire}) AS acquire_p50_ms, \
                percentile_cont(0.95) WITHIN GROUP (ORDER BY {acquire}) AS acquire_p95_ms, \
                COALESCE(SUM(tk.calls), 0)::int8 AS model_calls, \
                COALESCE(SUM(tk.failed_calls), 0)::int8 AS failed_model_calls, \
                COALESCE(SUM(tk.input_tokens), 0)::int8 AS input_tokens, \
                COALESCE(SUM(tk.output_tokens), 0)::int8 AS output_tokens \
         FROM agentic_runs ar \
         LEFT JOIN workspaces w ON ar.workspace_id = w.id \
         {TOKENS_JOIN} \
         WHERE ar.{ISOLATED_RUNS_PREDICATE} \
           AND ar.created_at >= now() - make_interval(days => $1){in_scope}",
        acquire = num("acquire_ms"),
    )
}

pub async fn list_runs(
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<RunsQuery>,
) -> Result<Paged<IsolationRunRow>, Response> {
    let kinds = kind_filter(q.kind.as_deref())?;
    let pagination = paginate(q.page, q.page_size);
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    // See `list_sql` for the parameters.
    let mut values: Vec<sea_orm::Value> = vec![
        kinds.into(),
        q.status.unwrap_or_default().into(),
        pagination.limit.into(),
        pagination.offset.into(),
    ];
    let in_scope = scope.sql_clause("w.org_id", &mut values);
    let sql = list_sql(&in_scope);
    let rows = IsolationRunRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(&db)
    .await
    .map_err(db_err)?;
    Ok(into_page(rows, &pagination, &uri))
}

pub async fn summary(
    scope: AdminScope,
    Query(q): Query<SummaryQuery>,
) -> Result<Json<IsolationSummary>, Response> {
    let days = window_days(q.days)?;
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    // $1 = days, then the grant-scope array when bounded.
    let mut values: Vec<sea_orm::Value> = vec![days.into()];
    let in_scope = scope.sql_clause("w.org_id", &mut values);
    let sql = summary_sql(&in_scope);
    let row = IsolationSummary::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .one(&db)
    .await
    .map_err(db_err)?
    .ok_or_else(|| db_err(sea_orm::DbErr::RecordNotFound("summary".into())))?;
    Ok(Json(row))
}

/// One page on the list contract; see `oxy_api_threads`' Explorer for why an
/// empty page past the first carries no total.
fn into_page(
    rows: Vec<IsolationRunRow>,
    pagination: &Pagination,
    uri: &Uri,
) -> Paged<IsolationRunRow> {
    let total = rows.first().map(|r| r.total_count);
    let seen = pagination.offset.saturating_add(rows.len() as i64);
    let more = total.is_some_and(|total| seen < total);
    let next = pagination.page.saturating_add(1).to_string();
    let page = pagination::page(rows, more, uri, &[("page", next)]);
    match total {
        Some(total) => page.with_total(total.max(0) as u64),
        None if pagination.offset == 0 => page.with_total(0),
        None => page,
    }
}

#[cfg(test)]
#[path = "isolation_runs_tests.rs"]
mod tests;
