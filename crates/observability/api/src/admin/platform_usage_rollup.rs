//! The two LLM meters that are not agent runs, read for Admin → Observability's
//! Cost panel and `/admin/metrics/*`.
//!
//! The run rollups (`cost_rollup`, `metrics_rollup`) price `agentic_runs` ×
//! `agentic_run_events`. Two other places record model spend, and until this
//! module nothing in admin read either, so a staff member looking at an org saw
//! $0 for the Claude CLI sandbox and for custom-app `ctx.llm.complete` calls:
//!
//! - `workspace_llm_usage_daily`: a platform surface's calls, per workspace,
//!   `source` and model (`isolation_agent`, `world_model_proxy`), written by
//!   `PgLlmCallGate`;
//! - `app_llm_usage_daily`: a custom app's calls, per app, function, environment
//!   and model. An app belongs to an org through `apps.org_id`; it has no
//!   workspace, so its rows carry a null `workspace_id`.
//!
//! **These are calls, not runs.** Every statement here projects `run_count` as
//! a literal `0` and the number of calls as `platform_calls`, so the existing
//! run row shapes read them unchanged and a call can never inflate a run count.
//! **Attendance cannot be known** for a daily rollup, so these rows join no
//! attendance bucket (they are in neither `scheduled` nor `interactive`).
//!
//! Dollars come from `oxy_shared::llm_usage::price`, the one rate table, in the
//! callers' folds. A model with no rate counts its tokens and its calls and
//! adds no dollars, as an unpriced run does.
//!
//! Every statement is built by a pure `*_sql()` function so the tests hold the
//! org fence and the model grouping against the SQL that runs.

use oxy_access::staff::scope::org_scope_clause;
use sea_orm::{DatabaseBackend, DbErr, FromQueryResult, Statement};
use uuid::Uuid;

/// The `by_surface` bucket of every custom-app row.
pub(super) const CUSTOM_APP_SURFACE: &str = "custom_app";

/// The `by_workspace` bucket of every custom-app row: an app has no workspace.
pub(super) const CUSTOM_APP_WORKSPACE: &str = "custom_apps";

/// Which orgs a statement may read.
#[derive(Debug, Clone, Copy)]
pub(super) enum Fence<'a> {
    /// One org, bound as `$2` (the per-org Cost panel and org detail).
    Org,
    /// A bounded grant's org list, or `None` for an unbounded reader; bound
    /// after `$1` by [`org_scope_clause`]. `Some(&[])` matches nothing.
    Scope(Option<&'a [Uuid]>),
}

/// The window, over the table's `day` column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Window {
    Current,
    /// The `days` before the current window, which tile with it.
    Prior,
}

impl Window {
    fn day_predicate(self) -> &'static str {
        match self {
            Window::Current => "u.day >= (now() - make_interval(days => $1))::date",
            Window::Prior => {
                "u.day >= (now() - make_interval(days => $1 * 2))::date \
                 AND u.day < (now() - make_interval(days => $1))::date"
            }
        }
    }
}

/// `WITH platform_usage AS (...)`: both meters as one relation of
/// `(day, workspace_id, org_id, surface, model, tokens, calls)`.
///
/// `$1` is the window in days; `$2` the org under [`Fence::Org`]. Each branch
/// reaches its org by a join (`workspaces.org_id`, `apps.org_id`) and is fenced
/// there, so neither can read a row of another org.
fn platform_usage_cte(fence: Fence, values: &mut Vec<sea_orm::Value>, window: Window) -> String {
    let (ws_fence, app_fence) = match fence {
        Fence::Org => (
            " AND w.org_id = $2".to_string(),
            " AND a.org_id = $2".to_string(),
        ),
        Fence::Scope(scope) => (
            org_scope_clause("w.org_id", scope, values),
            org_scope_clause("a.org_id", scope, values),
        ),
    };
    let day = window.day_predicate();
    format!(
        "WITH platform_usage AS ( \
            SELECT u.day AS day, u.workspace_id AS workspace_id, w.org_id AS org_id, \
                   u.source AS surface, u.model AS model, u.input_tokens AS input_tokens, \
                   u.output_tokens AS output_tokens, u.cache_write_tokens AS cache_creation, \
                   u.cache_read_tokens AS cache_read, u.calls AS calls \
            FROM workspace_llm_usage_daily u \
            JOIN workspaces w ON u.workspace_id = w.id \
            WHERE {day}{ws_fence} \
            UNION ALL \
            SELECT u.day, NULL::uuid, a.org_id, '{CUSTOM_APP_SURFACE}', u.model, \
                   u.input_tokens, u.output_tokens, u.cache_write_tokens, \
                   u.cache_read_tokens, u.calls \
            FROM app_llm_usage_daily u \
            JOIN apps a ON u.app_id = a.id \
            WHERE {day}{app_fence} \
        ) "
    )
}

/// The columns every grouping sums. `run_count` is a literal zero: see the
/// module docs.
const SUMS: &str = "SUM(input_tokens)::bigint AS input_tokens, \
     SUM(output_tokens)::bigint AS output_tokens, \
     SUM(cache_creation)::bigint AS cache_creation, \
     SUM(cache_read)::bigint AS cache_read, \
     0::bigint AS run_count, \
     SUM(calls)::bigint AS platform_calls";

/// `(day, model)`: the window total and the daily series.
pub(super) fn days_sql(fence: Fence, values: &mut Vec<sea_orm::Value>, window: Window) -> String {
    format!(
        "{cte} SELECT to_char(day, 'YYYY-MM-DD') AS day, model, {SUMS} \
         FROM platform_usage GROUP BY day, model ORDER BY day",
        cte = platform_usage_cte(fence, values, window),
    )
}

/// `(model, model)`.
pub(super) fn by_model_sql(values: &mut Vec<sea_orm::Value>) -> String {
    format!(
        "{cte} SELECT model AS bucket, model AS label, model, {SUMS} \
         FROM platform_usage GROUP BY bucket, label, model",
        cte = platform_usage_cte(Fence::Org, values, Window::Current),
    )
}

/// `(workspace, model)`; a custom app's rows share one `custom_apps` bucket.
pub(super) fn by_workspace_sql(values: &mut Vec<sea_orm::Value>) -> String {
    format!(
        "{cte} SELECT COALESCE(pu.workspace_id::text, '{CUSTOM_APP_WORKSPACE}') AS bucket, \
         COALESCE(NULLIF(w.name, ''), pu.workspace_id::text, 'Custom apps') AS label, \
         pu.model AS model, \
         SUM(pu.input_tokens)::bigint AS input_tokens, \
         SUM(pu.output_tokens)::bigint AS output_tokens, \
         SUM(pu.cache_creation)::bigint AS cache_creation, \
         SUM(pu.cache_read)::bigint AS cache_read, \
         0::bigint AS run_count, \
         SUM(pu.calls)::bigint AS platform_calls \
         FROM platform_usage pu LEFT JOIN workspaces w ON pu.workspace_id = w.id \
         GROUP BY bucket, label, model",
        cte = platform_usage_cte(Fence::Org, values, Window::Current),
    )
}

/// `(surface, model)`: the table's own `source`, or `custom_app`.
pub(super) fn by_surface_sql(values: &mut Vec<sea_orm::Value>) -> String {
    format!(
        "{cte} SELECT surface AS bucket, surface AS label, model, {SUMS} \
         FROM platform_usage GROUP BY bucket, label, model",
        cte = platform_usage_cte(Fence::Org, values, Window::Current),
    )
}

/// `(org, model)` for the cross-tenant overview's leaderboard.
pub(super) fn by_org_sql(scope: Option<&[Uuid]>, values: &mut Vec<sea_orm::Value>) -> String {
    format!(
        "{cte} SELECT pu.org_id AS org_id, o.name AS org_name, o.slug AS org_slug, \
         pu.model AS model, \
         SUM(pu.input_tokens)::bigint AS input_tokens, \
         SUM(pu.output_tokens)::bigint AS output_tokens, \
         SUM(pu.cache_creation)::bigint AS cache_creation, \
         SUM(pu.cache_read)::bigint AS cache_read, \
         0::bigint AS run_count, \
         SUM(pu.calls)::bigint AS platform_calls \
         FROM platform_usage pu JOIN organizations o ON pu.org_id = o.id \
         GROUP BY pu.org_id, o.name, o.slug, pu.model",
        cte = platform_usage_cte(Fence::Scope(scope), values, Window::Current),
    )
}

/// `(org, model)` rows in the fleet list's shape, for either window.
///
/// `run_count` and `unattended_runs` are zero: these are calls.
pub(super) fn fleet_sql(
    scope: Option<&[Uuid]>,
    values: &mut Vec<sea_orm::Value>,
    window: Window,
) -> String {
    format!(
        "{cte} SELECT pu.org_id AS org_id, pu.model AS model, \
         SUM(pu.input_tokens)::bigint AS input_tokens, \
         SUM(pu.output_tokens)::bigint AS output_tokens, \
         SUM(pu.cache_creation)::bigint AS cache_creation, \
         SUM(pu.cache_read)::bigint AS cache_read, \
         0::bigint AS run_count, \
         0::bigint AS unattended_runs, \
         SUM(pu.calls)::bigint AS platform_calls \
         FROM platform_usage pu \
         GROUP BY pu.org_id, pu.model",
        cte = platform_usage_cte(Fence::Scope(scope), values, window),
    )
}

/// The fleet list's platform rows, narrowed to a grant. `Some(&[])` matches
/// nothing, as it does for runs.
pub(super) async fn fetch_fleet<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    days: i32,
    scope: Option<&[Uuid]>,
    window: Window,
) -> Result<Vec<T>, DbErr> {
    let mut values: Vec<sea_orm::Value> = vec![days.into()];
    let sql = fleet_sql(scope, &mut values, window);
    run(db, sql, values).await
}

async fn run<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    sql: String,
    values: Vec<sea_orm::Value>,
) -> Result<Vec<T>, DbErr> {
    T::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(db)
    .await
}

/// Values for a per-org statement: the window, then the org.
fn org_values(days: i32, org_id: Uuid) -> Vec<sea_orm::Value> {
    vec![days.into(), org_id.into()]
}

/// One org's `(day, model)` rows over `window`.
pub(super) async fn fetch_org_days<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    days: i32,
    org_id: Uuid,
    window: Window,
) -> Result<Vec<T>, DbErr> {
    let mut values = org_values(days, org_id);
    let sql = days_sql(Fence::Org, &mut values, window);
    run(db, sql, values).await
}

/// `(day, model)` rows for the cross-tenant overview, narrowed to a grant.
pub(super) async fn fetch_scoped_days<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    days: i32,
    scope: Option<&[Uuid]>,
) -> Result<Vec<T>, DbErr> {
    let mut values: Vec<sea_orm::Value> = vec![days.into()];
    let sql = days_sql(Fence::Scope(scope), &mut values, Window::Current);
    run(db, sql, values).await
}

/// `(org, model)` rows for the overview's leaderboard, narrowed to a grant.
pub(super) async fn fetch_scoped_orgs<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    days: i32,
    scope: Option<&[Uuid]>,
) -> Result<Vec<T>, DbErr> {
    let mut values: Vec<sea_orm::Value> = vec![days.into()];
    let sql = by_org_sql(scope, &mut values);
    run(db, sql, values).await
}

/// One org's rows grouped by `dimension`.
#[derive(Debug, Clone, Copy)]
pub(super) enum Dimension {
    Model,
    Workspace,
    Surface,
}

pub(super) async fn fetch_org_buckets<T: FromQueryResult>(
    db: &sea_orm::DatabaseConnection,
    days: i32,
    org_id: Uuid,
    dimension: Dimension,
) -> Result<Vec<T>, DbErr> {
    let mut values = org_values(days, org_id);
    let sql = match dimension {
        Dimension::Model => by_model_sql(&mut values),
        Dimension::Workspace => by_workspace_sql(&mut values),
        Dimension::Surface => by_surface_sql(&mut values),
    };
    run(db, sql, values).await
}

#[cfg(test)]
#[path = "platform_usage_rollup_tests.rs"]
mod tests;
