//! `POST /api/projects/{project_id}/query` — SQL proxy for custom-app bundles.
//!
//! Accepts a JSON body `{ sql, database?, params? }`. Cookie auth gates the
//! request; the caller must be a member of the org that owns the
//! workspace identified by `project_id`.
//!
//! `params` fill the `{{ params.X | sqlquote }}` / `{{ params.X }}`
//! placeholders in `sql`, quoted by the rule of `database`'s engine — see
//! `super::query_params`. Everything below applies to the SQL that results.
//!
//! Security gates applied before execution:
//!   1. Origin check — `Origin` / `Referer` must match the request's own host
//!      (same-domain deployment) or be one of the canonical Vite dev origins,
//!      or be absent for non-browser clients.
//!   2. SELECT/WITH-only — the first non-comment, non-whitespace token must be
//!      SELECT or WITH. Rejects DELETE / DROP / INSERT / UPDATE at the proxy.
//!   3. 10 000-row cap — the query is wrapped in an outer `LIMIT` subquery so
//!      a `SELECT * FROM huge_table` cannot OOM the server. If the caller
//!      already supplies a smaller LIMIT, the outer wrap is a no-op ceiling.
//!
//! Returns `{ columns, rows, truncated }` on success — `truncated` is `true`
//! when the result was capped at `MAX_ROWS`.

use std::sync::Arc;

use agentic_connector::{ConnectorError, DatabaseConnector, QueryFailedDetails};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use tracing::{error, instrument, warn};
use uuid::Uuid;

use super::admitted::{Admitted, ResultKey, connector_for};
use crate::CustomAppsAgentState;
use crate::ports::{AgentContext, Flight};

use crate::custom_apps_gates::check_custom_app_read_gates;
use agentic_connector::typed_rows::typed_stream_to_json_objects;
use oxy_custom_apps::read_only_sql::{is_read_only_sql, wrap_with_limit};
use oxy_shared::pin_scope::scope_for;
// `{ message }`, the envelope this endpoint has always answered errors in.
use oxy_shared::errors::OxyError;
use oxy_workspace_request::custom_app_http::{
    err, err_with_code, parse_versioned_body, wants_refresh,
};
use utoipa::ToSchema;

// ── Constants ─────────────────────────────────────────────────────────────────

/// Maximum number of rows returned by a single query. The SQL is wrapped in an
/// outer subquery with this limit so the cap is applied at the warehouse, not
/// after materialising the full result set in memory.
const MAX_ROWS: usize = 10_000;

// ── Request / Response shapes ────────────────────────────────────────────────

/// Request body for `POST /api/projects/{project_id}/query`.
///
/// `sql` is required (non-empty). `database` is optional.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct QueryRequest {
    /// Raw SQL to execute. Required and non-empty.
    pub sql: String,
    /// Database name from config.yml. Falls back to the project's default
    /// database when absent or empty.
    pub database: Option<String>,
    /// Skip native column-type introspection and return every value as text
    /// (the connector's `execute_query_full_untyped` path). The world-model
    /// dashboard sets this: its tiles already `::VARCHAR`-cast every column, so
    /// airhouse's per-query `DESCRIBE` round-trip is pure overhead. Defaults to
    /// false (typed path) for every other caller.
    #[serde(default)]
    pub untyped: bool,
    /// Values for the `{{ params.X | sqlquote }}` / `{{ params.X }}`
    /// placeholders in `sql`: strings, numbers, booleans or null. Absent,
    /// `sql` is run as sent and nothing in it is read as a placeholder.
    #[serde(default)]
    #[schema(value_type = Option<Object>)]
    pub params: Option<serde_json::Map<String, JsonValue>>,
}

/// Response body — columnar table shape.
///
/// Column order matches first-seen key order across all rows (using an
/// `IndexMap` for stable iteration). Missing cells in a row become
/// `JsonValue::Null`. `truncated` is `true` when the result hit `MAX_ROWS`.
#[derive(Debug, Serialize, ToSchema)]
pub struct QueryResponse {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<JsonValue>>,
    pub truncated: bool,
}

// ── Handler ───────────────────────────────────────────────────────────────────

/// `POST /api/projects/{project_id}/query`
///
/// Auth → origin check → body validation → workspace lookup → org-membership →
/// connector resolution → SELECT gate → SQL execution → columnar reshape.
/// Run SQL through a project, against its default (or a named) database.
///
/// The project-scoped twin of `/{workspace_id}/sql/query`, and the one a
/// custom app uses: the project id carries the workspace, so no workspace id is
/// needed. `deny_unknown_fields` is on, so a misspelled key is a 400 rather
/// than a silently ignored option.
#[utoipa::path(
    method(post),
    path = "/projects/{project_id}/query",
    params(
        ("project_id" = Uuid, Path, description = "Project UUID")
    ),
    request_body = QueryRequest,
    responses(
        (status = OK, description = "Columnar result set; `truncated` is true when the row cap was hit", body = QueryResponse, content_type = "application/json"),
        (status = BAD_REQUEST, description = "Empty SQL, an unknown field, or a statement the SELECT gate refused"),
        (status = FORBIDDEN, description = "Origin check or org membership failed")
    ),
    security(
        ("BearerAuth" = [])
    )
)]
#[instrument(skip_all, fields(project_id = %project_id))]
pub async fn run_query(
    State(state): State<CustomAppsAgentState>,
    Path(project_id): Path<Uuid>,
    uri: Uri,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    // ── 1. Gates: auth → origin → user → DB → workspace → org-membership ──
    //
    // Body stays as raw bytes through the gate chain so the auth +
    // origin checks always run before any extractor-shaped error
    // leaks route existence or body schema to an unauthenticated
    // caller.
    let gate = match check_custom_app_read_gates(&headers, project_id).await {
        Ok(c) => c,
        Err(resp) => return resp,
    };
    let admitted = Admitted::new(state, gate, project_id);
    answer_query(&admitted, &body, wants_refresh(uri.query())).await
}

/// `/query`'s answer to `body` for a request the gate already admitted:
/// exactly the response the endpoint gives, success or error. `/boot` runs
/// each of its `query` items through here, so an item and the single request
/// share every rule below and every cache entry.
pub(crate) async fn answer_query(admitted: &Admitted, body: &[u8], refresh: bool) -> Response {
    match query_answer(admitted, body, refresh).await {
        Ok(answer) | Err(answer) => answer,
    }
}

async fn query_answer(
    admitted: &Admitted,
    body: &[u8],
    refresh: bool,
) -> Result<Response, Response> {
    // ── 2. Parse + validate body ─────────────────────────────────────────
    let req: QueryRequest = parse_versioned_body(body)?;
    if req.sql.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "`sql` must be non-empty"));
    }

    // ── 3. Build workspace context ────────────────────────────────────────
    let proj_ctx = admitted.context().await?;

    // ── 4. Resolve connector ──────────────────────────────────────────────
    let db_name = database_name(req.database.as_deref(), &*proj_ctx.source())?;

    // ── 4a. Write the caller's params into the SQL ────────────────────────
    let sql = match &req.params {
        Some(params) => bind_sql(admitted, &*proj_ctx, &db_name, &req.sql, params)?,
        None => req.sql,
    };
    let key = ResultKey {
        // `untyped` selects a different execution path (`execute_query_full_untyped`
        // returns every cell as text), so the two produce different bodies for the
        // same SQL. They must never share a cache entry or whichever caller writes
        // first wins and the other reads the wrong cell types. Namespace by the flag,
        // exactly as `semantic_query` does for its `?debug=1` shape.
        ns: if req.untyped {
            "query-untyped"
        } else {
            "query"
        },
        // A pinned staging request may resolve a different `config.yml` (its
        // branch's databases), so it gets its own partition.
        scope: format!("{db_name}{}", scope_for(admitted.gate.staging_pin())),
        key: sql,
    };
    // Held until after the cache write below (and dropped on every early
    // return), so concurrent identical queries wait for this one.
    let _flight = match admitted.flight(&key, refresh).await {
        Flight::Hit(body) => return Ok(json_body(body)),
        lead_or_run => lead_or_run,
    };
    let connector = connector_for(&*proj_ctx, &db_name).await?;

    // ── 5. Execute query ─────────────────────────────────────────────────
    let response = run_sql_query(connector, &key.key, req.untyped).await?;
    Ok(admitted.store(&key, &response, "query"))
}

/// `sql` with the caller's `params` written in, by the rule of `db_name`'s
/// engine, read from `config.yml`: no connector is built to quote a value,
/// and the cache is keyed by the SQL that will run. A database `config.yml`
/// does not hold is answered as resolving the connector would answer it, not
/// as an engine nobody named — every configured engine has a rule.
fn bind_sql(
    admitted: &Admitted,
    proj_ctx: &dyn AgentContext,
    db_name: &str,
    sql: &str,
    params: &serde_json::Map<String, JsonValue>,
) -> Result<String, Response> {
    let literal = match proj_ctx.source().resolve_database(db_name) {
        Ok(database) => admitted
            .state
            .workspaces
            .string_literal(&database.database_type),
        Err(oxy_config::ConfigError::Configuration(msg)) => {
            return Err(err(StatusCode::BAD_REQUEST, msg));
        }
        Err(e) => {
            // Not the caller's to fix: the same class step 4 answers 500.
            error!("resolve database '{db_name}' to quote params: {e}");
            return Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("could not read database '{db_name}' from config.yml"),
            ));
        }
    };
    super::query_params::bind_params(sql, params, literal)
        .map_err(|why| err(StatusCode::BAD_REQUEST, why))
}

/// An already-serialised JSON body as the response.
pub(super) fn json_body(body: Bytes) -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        body,
    )
        .into_response()
}

/// The database a `/query` runs on: the bundle's `database` when it names
/// one, else the project's configured default (`defaults.database` in
/// config.yml), else the first listed database. An empty-string lookup
/// against `resolve_database` would otherwise return ConfigurationError and
/// surface as an unhelpful 400 to the bundle.
fn database_name(
    requested: Option<&str>,
    config: &dyn oxy_config::workspace_source::WorkspaceSource,
) -> Result<String, Response> {
    match requested {
        Some(name) if !name.is_empty() => Ok(name.to_string()),
        _ => {
            if let Some(default) = config.default_database_ref() {
                Ok(default.clone())
            } else if let Some(first) = config.list_databases().first() {
                Ok(first.name.clone())
            } else {
                Err(err(
                    StatusCode::BAD_REQUEST,
                    "this project has no databases configured; add one in config.yml",
                ))
            }
        }
    }
}

/// The response for a statement the warehouse refused. A refusal for capacity
/// (`QueryFailedDetails::is_capacity_refusal`) is `OxyError::AtCapacity`, whose
/// status comes from `OxyError`'s one mapping (503), with a reason that says to
/// retry; anything else is the request's fault and stays a 400 with
/// `otherwise`, the detail kept in the server log.
pub(super) fn query_failed_response(
    detail: &QueryFailedDetails,
    otherwise: &'static str,
) -> Response {
    if detail.is_capacity_refusal() {
        let reason = "the warehouse is at capacity right now; retry with backoff";
        let status = StatusCode::from(OxyError::AtCapacity(reason.to_string()));
        return err_with_code(status, reason, "warehouse_at_capacity");
    }
    err(StatusCode::BAD_REQUEST, otherwise)
}

/// Execute SQL via the connector and return the columnar `QueryResponse`.
///
/// Before executing:
///   - Rejects queries whose first token is not SELECT or WITH (Fix 2).
///   - Wraps the caller's SQL in an outer `LIMIT` subquery capped at
///     `MAX_ROWS` (Fix 3).
///
/// Error messages are sanitised before returning to the caller; the full
/// detail is logged server-side (Fix 4).
async fn run_sql_query(
    connector: Arc<dyn DatabaseConnector>,
    sql: &str,
    untyped: bool,
) -> Result<QueryResponse, Response> {
    // Gate: only SELECT / WITH are allowed through the proxy.
    if !is_read_only_sql(sql) {
        return Err(err(
            StatusCode::FORBIDDEN,
            "only SELECT/WITH queries are allowed via this endpoint",
        ));
    }

    // Wrap in an outer LIMIT so a `SELECT * FROM huge_table` cannot OOM the
    // server. If the caller already has a smaller LIMIT, the outer wrap is a
    // no-op ceiling — results are still correct.
    let limited_sql = wrap_with_limit(sql, MAX_ROWS);

    // `untyped` callers (the world-model dashboard, which already `::VARCHAR`-casts
    // every column) take the connector's fast path: skips airhouse's per-query
    // `DESCRIBE` round-trip and returns text cells. Everyone else stays typed.
    let query_result = if untyped {
        connector.execute_query_full_untyped(&limited_sql).await
    } else {
        connector.execute_query_full(&limited_sql).await
    };
    let stream = match query_result {
        Ok(s) => s,
        Err(ConnectorError::QueryFailed(detail)) => {
            warn!(detail = ?detail.message, code = ?detail.code, "query proxy: query failed");
            return Err(query_failed_response(
                &detail,
                "query failed; see server logs for details",
            ));
        }
        Err(ConnectorError::ConnectionError(msg)) => {
            error!(msg = ?msg, "query proxy: warehouse connection failed");
            return Err(err(StatusCode::BAD_GATEWAY, "warehouse connection failed"));
        }
        Err(ConnectorError::Other(msg)) => {
            error!(msg = ?msg, "query proxy: query execution error");
            return Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "query execution failed",
            ));
        }
    };

    let (objects, connector_truncated) = match typed_stream_to_json_objects(stream).await {
        Ok(rows) => rows,
        Err(e) => {
            error!("row conversion failed: {e}");
            return Err(err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "failed to convert query results",
            ));
        }
    };

    // Truncated if the soft row cap filled OR the connector hit its byte/row
    // backstop — the latter can stop *below* MAX_ROWS on wide rows, which the
    // length check alone would miss.
    //
    // `/semantic-query` fetches `MAX_ROWS + 1` and compares `>` to make this
    // exact. This endpoint is left as-is deliberately: changing its truncation
    // semantics was out of scope for that change, and the false positive on a
    // result that is exactly MAX_ROWS rows is conservative in the safe
    // direction. So the two endpoints can answer "is this complete?"
    // differently at the boundary — that divergence is known, not an oversight.
    let truncated = objects.len() == MAX_ROWS || connector_truncated;
    Ok(json_objects_to_table(objects, truncated))
}

// The read-only gate and the outer-LIMIT wrap are `oxy_custom_apps::read_only_sql`
// (domain CA3), shared with the function seam's `ctx.query`
// (`oxy_server::surface_contexts::custom_apps`), so the two call sites cannot drift.

// ── Reshape helper ────────────────────────────────────────────────────────────

/// Convert `Vec<JsonValue>` (each value is a `{col: value}` object) into the
/// columnar `{ columns, rows, truncated }` shape.
///
/// Column order is determined by first-seen key order across all rows;
/// subsequent rows that are missing a key get `JsonValue::Null` in that
/// column's slot.
pub fn json_objects_to_table(objects: Vec<JsonValue>, truncated: bool) -> QueryResponse {
    // Build a stable column index using an IndexMap (preserves insertion order).
    let mut col_index: IndexMap<String, usize> = IndexMap::new();

    for obj in &objects {
        if let Some(map) = obj.as_object() {
            for key in map.keys() {
                let next = col_index.len();
                col_index.entry(key.clone()).or_insert(next);
            }
        }
    }

    let columns: Vec<String> = col_index.keys().cloned().collect();
    let col_count = columns.len();

    let rows: Vec<Vec<JsonValue>> = objects
        .into_iter()
        .map(|obj| {
            let mut row = vec![JsonValue::Null; col_count];
            if let Some(map) = obj.as_object() {
                for (k, v) in map {
                    if let Some(&idx) = col_index.get(k) {
                        row[idx] = v.clone();
                    }
                }
            }
            row
        })
        .collect();

    QueryResponse {
        columns,
        rows,
        truncated,
    }
}

// ── Unit tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
