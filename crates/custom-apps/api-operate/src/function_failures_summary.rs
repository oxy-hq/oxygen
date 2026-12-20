//! `GET /api/customer-apps/function-failures/summary` — the failure feed
//! ([`function_failures`](super::function_failures)) grouped by app and
//! function, worst first: "what is failing, how often, since when", one row
//! per function rather than one per invocation.
//!
//! It is the feed with a `GROUP BY`: the same window rules ([`Request`]), the
//! same failure rule (`failed_in_window`, the migration's predicate verbatim,
//! so the failure-feed partial index answers it), the same production-only
//! rule and the same scope (`AdminScope`: a bounded caller sees their orgs'
//! apps, and an out-of-scope `org_id` / `app_id` is an empty answer, never a
//! refusal). Each group says whether the app's functions, or that function,
//! are paused, so the console can offer Pause or show Paused beside it.
//!
//! **Bounded.** At most [`MAX_GROUPS`] groups come back, the worst first by
//! `failures` then `last_failed_at`; `truncated` says more existed.
//! `total_failures` counts every failure in the window and scope, not only
//! the returned groups' (one more `COUNT` over the same rows).
//! `sample_error` is the newest failure's text, cut to [`SAMPLE_CHARS`].

use std::collections::{BTreeSet, HashMap};

use axum::Json;
use axum::extract::Query;
use axum::extract::rejection::QueryRejection;
use chrono::{DateTime, Utc};
use entity::prelude::Apps;
use entity::{app_function_invocations, apps};
use oxy_access::staff::admin_scope::AdminScope;
use oxy_custom_apps_runtime::function_pauses::FunctionPauses;
use oxy_platform::db::establish_connection;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::environment_scope::ScopeError;
use super::function_failures::{
    FailuresQuery, OrgFacts, Request, app_ids_in_scope, failed_in_window, org_facts,
};

/// The most groups one answer holds.
pub const MAX_GROUPS: usize = 200;
/// The longest `sample_error`, in characters.
pub const SAMPLE_CHARS: usize = 500;

/// `?since=&until=&org_id=&app_id=`.
#[derive(Debug, Default, Deserialize)]
pub struct SummaryQuery {
    pub since: Option<String>,
    pub until: Option<String>,
    pub org_id: Option<Uuid>,
    pub app_id: Option<Uuid>,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FailureSummary {
    pub since: String,
    pub until: String,
    pub groups: Vec<FailureGroup>,
    pub total_failures: u64,
    pub truncated: bool,
}

/// One function's failures in the window.
#[derive(Debug, Serialize, PartialEq)]
pub struct FailureGroup {
    pub org_id: Uuid,
    pub org_slug: Option<String>,
    pub org_name: Option<String>,
    pub app_id: Uuid,
    pub app_slug: String,
    pub app_name: String,
    pub function_name: String,
    pub failures: u64,
    pub first_failed_at: String,
    pub last_failed_at: String,
    /// The distinct recorded kinds, sorted; rows from before kinds were
    /// stored add none.
    pub kinds: Vec<String>,
    /// How many distinct fingerprints: the same one on every failure is one
    /// bug.
    pub fingerprints: u64,
    pub sample_error: Option<String>,
    /// The app's functions are paused as a whole.
    pub functions_paused: bool,
    /// This function has a pause of its own that still holds.
    pub function_paused: bool,
}

#[derive(Debug, FromQueryResult)]
struct GroupRow {
    app_id: Uuid,
    function_name: String,
    failures: i64,
    first_failed_at: DateTime<Utc>,
    last_failed_at: DateTime<Utc>,
    kinds: Option<String>,
    fingerprints: i64,
    sample_error: Option<String>,
}

pub async fn summarize_function_failures(
    scope: AdminScope,
    query: Result<Query<SummaryQuery>, QueryRejection>,
) -> Result<Json<FailureSummary>, ScopeError> {
    let Query(q) = query.map_err(|e| {
        ScopeError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_query",
            e.to_string(),
        )
    })?;
    let now = Utc::now();
    let request = Request::from_query(
        &FailuresQuery {
            since: q.since,
            until: q.until,
            org_id: q.org_id,
            app_id: q.app_id,
            ..Default::default()
        },
        now,
    )?;
    let db = establish_connection()
        .await
        .map_err(|e| ScopeError::internal("DB connection error", e))?;
    Ok(Json(summary(&db, scope.orgs(), &request, now).await?))
}

/// `request`'s failures grouped, limited to the apps of `scope`'s orgs
/// (`None`: all).
pub async fn summary(
    db: &DatabaseConnection,
    scope: Option<&[Uuid]>,
    request: &Request,
    now: DateTime<Utc>,
) -> Result<FailureSummary, ScopeError> {
    let narrowed = scope.is_some() || request.org_id.is_some() || request.app_id.is_some();
    let app_ids = if narrowed {
        Some(app_ids_in_scope(db, scope, request).await?)
    } else {
        None
    };
    let empty = FailureSummary {
        since: request.since.to_rfc3339(),
        until: request.until.to_rfc3339(),
        groups: Vec::new(),
        total_failures: 0,
        truncated: false,
    };
    if app_ids.as_ref().is_some_and(Vec::is_empty) {
        return Ok(empty);
    }
    let failed = |e: sea_orm::DbErr| ScopeError::internal("function failure summary failed", e);
    let total_failures = failed_in_window(app_ids.clone(), request)
        .count(db)
        .await
        .map_err(failed)?;
    let mut rows = grouped(app_ids, request).all(db).await.map_err(failed)?;
    let truncated = rows.len() > MAX_GROUPS;
    rows.truncate(MAX_GROUPS);
    let apps = app_facts(db, rows.iter().map(|r| r.app_id)).await?;
    let orgs = org_facts(db, apps.values().map(|a| a.org_id)).await?;
    let groups = rows
        .into_iter()
        .filter_map(|row| {
            let app = apps.get(&row.app_id)?;
            Some(group(row, app, orgs.get(&app.org_id), now))
        })
        .collect();
    Ok(FailureSummary {
        groups,
        total_failures,
        truncated,
        ..empty
    })
}

/// One row per `(app, function)` with failures, worst first, one past
/// [`MAX_GROUPS`] so `truncated` is known.
fn grouped(
    app_ids: Option<Vec<Uuid>>,
    request: &Request,
) -> sea_orm::Selector<sea_orm::SelectModel<GroupRow>> {
    use app_function_invocations::Column as C;
    failed_in_window(app_ids, request)
        .select_only()
        .column(C::AppId)
        .column(C::FunctionName)
        .column_as(Expr::cust("COUNT(*)"), "failures")
        .column_as(Expr::cust("MIN(created_at)"), "first_failed_at")
        .column_as(Expr::cust("MAX(created_at)"), "last_failed_at")
        .column_as(
            Expr::cust("string_agg(DISTINCT error_kind, ',' ORDER BY error_kind)"),
            "kinds",
        )
        .column_as(
            Expr::cust("COUNT(DISTINCT failure_fingerprint)"),
            "fingerprints",
        )
        .column_as(
            // Cut each text before it is aggregated: the array holds one entry
            // per failure, and a function failing all week has many.
            Expr::cust(format!(
                "(array_agg(LEFT(error, {SAMPLE_CHARS}) ORDER BY created_at DESC, id DESC))[1]"
            )),
            "sample_error",
        )
        .group_by(C::AppId)
        .group_by(C::FunctionName)
        .order_by_desc(Expr::cust("COUNT(*)"))
        .order_by_desc(Expr::cust("MAX(created_at)"))
        .limit(MAX_GROUPS as u64 + 1)
        .into_model::<GroupRow>()
}

/// The slice of an `apps` row a group carries.
struct AppFacts {
    org_id: Uuid,
    slug: String,
    name: String,
    functions_paused: bool,
    pauses: serde_json::Value,
}

async fn app_facts(
    db: &DatabaseConnection,
    ids: impl Iterator<Item = Uuid>,
) -> Result<HashMap<Uuid, AppFacts>, ScopeError> {
    let ids: BTreeSet<Uuid> = ids.collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = Apps::find()
        .filter(apps::Column::Id.is_in(ids))
        .all(db)
        .await
        .map_err(|e| ScopeError::internal("apps lookup failed", e))?;
    Ok(rows
        .into_iter()
        .map(|a| {
            let facts = AppFacts {
                org_id: a.org_id,
                slug: a.slug,
                name: a.name,
                functions_paused: a.functions_paused,
                pauses: a.function_pauses,
            };
            (a.id, facts)
        })
        .collect())
}

fn group(
    row: GroupRow,
    app: &AppFacts,
    org: Option<&OrgFacts>,
    now: DateTime<Utc>,
) -> FailureGroup {
    let pauses = FunctionPauses::from_json(&app.pauses);
    let org = org.cloned().unwrap_or_default();
    FailureGroup {
        org_id: app.org_id,
        org_slug: org.slug,
        org_name: org.name,
        app_id: row.app_id,
        app_slug: app.slug.clone(),
        app_name: app.name.clone(),
        failures: row.failures.max(0) as u64,
        first_failed_at: row.first_failed_at.to_rfc3339(),
        last_failed_at: row.last_failed_at.to_rfc3339(),
        kinds: row
            .kinds
            .map(|k| k.split(',').map(str::to_string).collect())
            .unwrap_or_default(),
        fingerprints: row.fingerprints.max(0) as u64,
        sample_error: row.sample_error,
        functions_paused: pauses.app_paused(app.functions_paused, now),
        function_paused: pauses.function_note(&row.function_name, now).is_some(),
        function_name: row.function_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_group_reads_the_apps_pauses_as_of_now() {
        let now = Utc::now();
        let app = AppFacts {
            org_id: Uuid::nil(),
            slug: "a".into(),
            name: "A".into(),
            functions_paused: false,
            pauses: serde_json::json!({
                "sync": { "scope": "schedule", "reason": "r", "by": "x", "at": "2026-12-01T00:00:00Z" },
                "old": { "scope": "all", "reason": "r", "by": "x", "at": "2026-12-01T00:00:00Z",
                         "until": "2026-12-02T00:00:00Z" },
            }),
        };
        let row = |name: &str| GroupRow {
            app_id: Uuid::nil(),
            function_name: name.into(),
            failures: 3,
            first_failed_at: now,
            last_failed_at: now,
            kinds: Some("host_call,timeout".into()),
            fingerprints: 2,
            sample_error: None,
        };
        let sync = group(row("sync"), &app, None, now);
        assert!(sync.function_paused && !sync.functions_paused);
        assert_eq!(sync.kinds, ["host_call", "timeout"]);
        assert!(!group(row("old"), &app, None, now).function_paused);
        assert!(!group(row("other"), &app, None, now).function_paused);
    }
}
