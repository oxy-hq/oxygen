//! `/admin/explorer/*` — cross-tenant, read-only search over the DB resources
//! operators reach for when debugging: **threads** and **runs**. Each row is
//! enriched with the workspace / org / user it belongs to and deep-link ids,
//! so an operator can go from "this conversation looks broken" straight to the
//! owning tenant.
//!
//! Gated on `Action::PlatformExplorer` (`view_tenants`) by this crate's admin
//! section (the capability `admin::router` gave it in `oxy-app`, before the
//! admin split).
//! Read-only — no mutations live here.
//!
//! **Narrowed by the caller's grant scope, in the query.** "Cross-tenant" is what an
//! unbounded grant sees. `view_tenants` is held by every Global Admin whatever their
//! bound and the capability gate cannot see scope, so both searches add
//! `w.org_id = ANY(<the grant's orgs>)` for a bounded caller — ahead of `LIMIT` and
//! inside the `COUNT(*) OVER()` window, so neither a page nor the total includes a
//! row from an org the grant does not name. A thread or run whose workspace has no
//! org (or that has no workspace) is platform-level: unbounded grants and the Global
//! Owner only. See `oxy_server_authz::staff::admin_scope::AdminScope`.
//!
//! Both order by a total order (the id breaks a tie in `created_at`), so an
//! OFFSET page neither repeats a row nor skips one. Results page on the console's
//! one list contract (`oxy_surface_core::pagination`):
//! a bare array, `Link: rel="next"` carrying the filters forward, and
//! `x-total-count` from a `COUNT(*) OVER()` window, so the count costs no second
//! round trip. `page` (1-indexed) and `page_size` pick the page; a client follows
//! the link rather than building them. `status` and `source_type` narrow the
//! free-text `search`, and an optional `org_id` scopes results to a single tenant —
//! this is what powers the org-360 Activity tab (vs. the cross-tenant Explorer
//! page, which omits it).
//!
//! Perf note: the search uses leading-wildcard `ILIKE '%term%'`, which can't
//! use a btree index and falls back to a sequential scan across every tenant's
//! `threads` / `agentic_runs`. The empty-term default is cheap (`ORDER BY
//! created_at DESC LIMIT`); only an actual term triggers the scan, and this is
//! an infrequent operator path. If it ever becomes hot, add a `pg_trgm` GIN
//! index on the searched columns — deferred for now to avoid the extension +
//! migration surface.

use axum::Router;
use axum::extract::{OriginalUri, Query};
use axum::http::{StatusCode, Uri};
use axum::routing::get;
use chrono::{DateTime, FixedOffset};
use sea_orm::{DatabaseBackend, FromQueryResult, Statement};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use axum::response::{IntoResponse, Response};
use oxy_server_authz::staff::admin_scope::AdminScope;
use oxy_surface_core::admin_db::{connect, db_err};
use oxy_surface_core::pagination::{self, Paged};

pub(crate) fn router() -> Router {
    Router::new()
        .route("/explorer/threads", get(search_threads))
        .route("/explorer/runs", get(search_runs))
}

#[derive(Deserialize, Default)]
pub struct SearchQuery {
    pub search: Option<String>,
    pub status: Option<String>,
    pub source_type: Option<String>,
    /// Scope results to one tenant's workspaces. Omitted/empty = every tenant the
    /// caller's grant reaches.
    pub org_id: Option<String>,
    pub page: Option<u64>,
    pub page_size: Option<u64>,
}

/// Validate and normalize the optional `org_id` filter.
///
/// `None` / blank means "all tenants" and maps to `None`, which the SQL treats
/// as a passthrough (`$n IS NULL OR …`). A non-blank value MUST be a
/// well-formed UUID — anything else is a 400 rather than a silent all-tenant
/// scan, so a typo'd id can never widen an org-scoped query back to the whole
/// fleet. Returns a native `Uuid` so the predicate compares against the indexed
/// `workspaces.org_id` column directly, with no per-row `::text` cast.
fn normalize_org_id(raw: Option<String>) -> Result<Option<Uuid>, StatusCode> {
    match raw {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) => Uuid::parse_str(s.trim())
            .map(Some)
            .map_err(|_| StatusCode::BAD_REQUEST),
    }
}

struct Pagination {
    page: u64,
    limit: i64,
    offset: i64,
}

/// 1-indexed page, clamped to a sane row count per page. Clamped below too: a
/// `page_size` of 0 would be a `rel="next"` that never advances (see
/// `oxy_surface_core::pagination`). The offset saturates so `?page=<u64::MAX>` cannot
/// overflow.
fn paginate(page: Option<u64>, page_size: Option<u64>) -> Pagination {
    let page = page.unwrap_or(1).max(1);
    let limit = page_size.unwrap_or(25).clamp(1, 100) as i64;
    let offset = (page - 1).saturating_mul(limit as u64).min(i64::MAX as u64) as i64;
    Pagination {
        page,
        limit,
        offset,
    }
}

// Threads

#[derive(Serialize, Debug, FromQueryResult)]
pub struct ThreadRow {
    pub id: Uuid,
    pub title: String,
    pub input_snippet: String,
    pub source_type: String,
    pub is_processing: bool,
    pub created_at: DateTime<FixedOffset>,
    pub user_email: Option<String>,
    pub workspace_id: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    pub org_slug: Option<String>,
    #[serde(skip)]
    pub total_count: i64,
}

pub async fn search_threads(
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<SearchQuery>,
) -> Result<Paged<ThreadRow>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let org_id = normalize_org_id(q.org_id).map_err(IntoResponse::into_response)?;
    let pagination = paginate(q.page, q.page_size);
    let search = q.search.unwrap_or_default();

    // $1 = raw term (exact-id match + empty-term passthrough), $2 = ILIKE
    // pattern, $3 = source_type filter, $4 = status filter ("live" / "done" /
    // ""), $5 = limit, $6 = offset, $7 = org_id filter (NULL = no filter), then
    // the grant-scope array when the caller is bounded. Threads link to a
    // workspace via `project_id`; they have no `status` column, so the status
    // filter maps onto `is_processing`.
    let mut values: Vec<sea_orm::Value> = vec![
        search.clone().into(),
        format!("%{search}%").into(),
        q.source_type.unwrap_or_default().into(),
        q.status.unwrap_or_default().into(),
        pagination.limit.into(),
        pagination.offset.into(),
        org_id.into(),
    ];
    let in_scope = scope.sql_clause("w.org_id", &mut values);
    let sql = format!(
        "SELECT t.id AS id, t.title AS title, left(t.input, 200) AS input_snippet, \
                t.source_type AS source_type, t.is_processing AS is_processing, \
                t.created_at AS created_at, u.email AS user_email, \
                t.project_id AS workspace_id, w.name AS workspace_name, \
                w.org_id AS org_id, o.name AS org_name, o.slug AS org_slug, \
                COUNT(*) OVER() AS total_count \
         FROM threads t \
         LEFT JOIN users u ON t.user_id = u.id \
         LEFT JOIN workspaces w ON t.project_id = w.id \
         LEFT JOIN organizations o ON w.org_id = o.id \
         WHERE ($1 = '' OR t.title ILIKE $2 OR t.input ILIKE $2 OR t.output ILIKE $2 \
                OR t.id::text = $1) \
           AND ($3 = '' OR t.source_type = $3) \
           AND ($4 = '' \
                OR ($4 = 'live' AND t.is_processing) \
                OR ($4 = 'done' AND NOT t.is_processing)) \
           AND ($7 IS NULL OR w.org_id = $7){in_scope} \
         ORDER BY t.created_at DESC, t.id DESC \
         LIMIT $5 OFFSET $6"
    );
    let rows = ThreadRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(&db)
    .await
    .map_err(db_err)?;

    Ok(into_page(rows, &pagination, &uri))
}

// Runs

#[derive(Serialize, Debug, FromQueryResult)]
pub struct RunRow {
    pub id: String,
    pub question_snippet: String,
    pub task_status: Option<String>,
    pub source_type: Option<String>,
    pub error_message: Option<String>,
    pub created_at: DateTime<FixedOffset>,
    pub thread_id: Option<Uuid>,
    pub workspace_id: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    pub org_slug: Option<String>,
    pub user_email: Option<String>,
    #[serde(skip)]
    pub total_count: i64,
}

pub async fn search_runs(
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(q): Query<SearchQuery>,
) -> Result<Paged<RunRow>, Response> {
    let db = connect(&oxy_platform::ProcessPlatformDb).await?;
    let org_id = normalize_org_id(q.org_id).map_err(IntoResponse::into_response)?;
    let pagination = paginate(q.page, q.page_size);
    let search = q.search.unwrap_or_default();

    // $1 = raw term, $2 = ILIKE pattern, $3 = task_status filter,
    // $4 = source_type filter, $5 = limit, $6 = offset, $7 = org_id filter
    // (NULL = no filter), then the grant-scope array when the caller is
    // bounded. Originating user comes via the run's thread.
    let mut values: Vec<sea_orm::Value> = vec![
        search.clone().into(),
        format!("%{search}%").into(),
        q.status.unwrap_or_default().into(),
        q.source_type.unwrap_or_default().into(),
        pagination.limit.into(),
        pagination.offset.into(),
        org_id.into(),
    ];
    let in_scope = scope.sql_clause("w.org_id", &mut values);
    let sql = format!(
        "SELECT ar.id AS id, left(ar.question, 200) AS question_snippet, \
                ar.task_status AS task_status, ar.source_type AS source_type, \
                ar.error_message AS error_message, ar.created_at AS created_at, \
                ar.thread_id AS thread_id, ar.workspace_id AS workspace_id, \
                w.name AS workspace_name, w.org_id AS org_id, \
                o.name AS org_name, o.slug AS org_slug, u.email AS user_email, \
                COUNT(*) OVER() AS total_count \
         FROM agentic_runs ar \
         LEFT JOIN workspaces w ON ar.workspace_id = w.id \
         LEFT JOIN organizations o ON w.org_id = o.id \
         LEFT JOIN threads th ON ar.thread_id = th.id \
         LEFT JOIN users u ON th.user_id = u.id \
         WHERE ($1 = '' OR ar.question ILIKE $2 OR ar.error_message ILIKE $2 OR ar.id = $1) \
           AND ($3 = '' OR ar.task_status = $3) \
           AND ($4 = '' OR ar.source_type = $4) \
           AND ($7 IS NULL OR w.org_id = $7){in_scope} \
         ORDER BY ar.created_at DESC, ar.id DESC \
         LIMIT $5 OFFSET $6"
    );
    let rows = RunRow::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        sql,
        values,
    ))
    .all(&db)
    .await
    .map_err(db_err)?;

    Ok(into_page(rows, &pagination, &uri))
}

/// One page on the list contract: the rows, `rel="next"` when the window count
/// says more match past this page, and that count as `x-total-count`.
///
/// `COUNT(*) OVER()` rides along on each row, so an empty page carries no count.
/// On the first page that means nothing matched (total 0). Past it, the offset
/// landed beyond the last row (the match set shrank while the client paged), and
/// the page answers no total rather than a false 0; it has no next link either,
/// so the client stops there.
fn into_page<T: HasTotalCount>(rows: Vec<T>, pagination: &Pagination, uri: &Uri) -> Paged<T> {
    let total = rows.first().map(HasTotalCount::total_count);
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

trait HasTotalCount {
    fn total_count(&self) -> i64;
}

impl HasTotalCount for ThreadRow {
    fn total_count(&self) -> i64 {
        self.total_count
    }
}

impl HasTotalCount for RunRow {
    fn total_count(&self) -> i64 {
        self.total_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

    #[derive(Serialize)]
    struct Row(i64);
    impl HasTotalCount for Row {
        fn total_count(&self) -> i64 {
            self.0
        }
    }

    fn served(rows: Vec<Row>, page: u64, page_size: u64) -> Response {
        let uri: Uri =
            format!("/api/admin/explorer/threads?search=x&page={page}&page_size={page_size}")
                .parse()
                .unwrap();
        into_page(rows, &paginate(Some(page), Some(page_size)), &uri).into_response()
    }

    fn header_of(response: &Response, name: &str) -> Option<String> {
        response
            .headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_string())
    }

    #[test]
    fn a_page_short_of_the_count_links_the_next_one_with_the_filters() {
        let response = served(vec![Row(5), Row(5)], 1, 2);
        let link = header_of(&response, header::LINK.as_str()).unwrap();
        assert!(
            link.contains("page=2") && link.contains("search=x"),
            "{link}"
        );
        assert!(link.contains("rel=\"next\""), "{link}");
        assert_eq!(header_of(&response, "x-total-count").as_deref(), Some("5"));
    }

    #[test]
    fn the_page_that_reaches_the_count_is_the_last() {
        let response = served(vec![Row(5)], 3, 2);
        let link = header_of(&response, header::LINK.as_str()).unwrap();
        assert!(!link.contains("rel=\"next\""), "{link}");
        assert_eq!(header_of(&response, "x-total-count").as_deref(), Some("5"));
    }

    #[test]
    fn an_empty_first_page_counts_zero_and_a_page_past_the_end_counts_nothing() {
        let first = served(vec![], 1, 25);
        assert_eq!(header_of(&first, "x-total-count").as_deref(), Some("0"));
        let past = served(vec![], 9, 25);
        assert_eq!(header_of(&past, "x-total-count"), None);
        let link = header_of(&past, header::LINK.as_str()).unwrap();
        assert!(!link.contains("rel=\"next\""), "{link}");
    }

    #[test]
    fn page_size_is_clamped_at_both_ends_and_a_huge_page_does_not_overflow() {
        assert_eq!(paginate(None, Some(0)).limit, 1);
        assert_eq!(paginate(None, Some(10_000)).limit, 100);
        assert_eq!(paginate(Some(u64::MAX), Some(100)).offset, i64::MAX);
    }

    #[test]
    fn normalize_org_id_treats_none_and_blank_as_all_tenants() {
        assert_eq!(normalize_org_id(None).unwrap(), None);
        assert_eq!(normalize_org_id(Some(String::new())).unwrap(), None);
        assert_eq!(normalize_org_id(Some("   ".to_string())).unwrap(), None);
    }

    #[test]
    fn normalize_org_id_accepts_a_uuid_trimming_whitespace() {
        let id = "550e8400-e29b-41d4-a716-446655440000";
        assert_eq!(
            normalize_org_id(Some(format!(" {id} "))).unwrap(),
            Some(Uuid::parse_str(id).unwrap())
        );
    }

    #[test]
    fn normalize_org_id_rejects_non_uuid_with_bad_request() {
        // A typo'd id must 400, never silently fall back to an all-tenant scan.
        assert_eq!(
            normalize_org_id(Some("not-a-uuid".to_string())),
            Err(StatusCode::BAD_REQUEST)
        );
        assert_eq!(
            normalize_org_id(Some("123".to_string())),
            Err(StatusCode::BAD_REQUEST)
        );
    }
}
