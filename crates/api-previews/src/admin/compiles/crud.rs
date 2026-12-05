//! Single-revision compile operations: list, detail, run-now, manual
//! single-revision promote (rollback), and the uncompiled backfill.

use axum::Json;
use axum::extract::{OriginalUri, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait, Select};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use oxy_surface_core::pagination::{self, Paged, trim_overfetch};

use super::source::{self, CompileSource};
use super::{PromoteError, connect, db_err, error_body, promote_one};
use oxy_server_authz::staff::admin_scope::AdminScope;

// GET /admin/compiles

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    /// Rows per page. Defaults to 50, clamped to 1..=200.
    #[serde(default)]
    pub limit: Option<u32>,
    /// Rows to skip, newest first. A client follows `Link: rel="next"` rather than
    /// building it.
    #[serde(default)]
    pub offset: Option<u64>,
    /// Filter to one workspace.
    #[serde(default)]
    pub workspace_id: Option<Uuid>,
    /// Filter to every workspace in one organization (powers the org-360
    /// Compiles tab).
    #[serde(default)]
    pub org_id: Option<Uuid>,
    /// Filter by status. One of `compiling` / `ready` / `failed`.
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct CompileRow {
    pub revision_id: Uuid,
    pub workspace_id: Uuid,
    pub git_sha: String,
    pub branch: Option<String>,
    pub status: String,
    pub kind: String,
    pub owner_user_id: Option<Uuid>,
    pub compiler_version: String,
    pub schema_version: i32,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
    pub file_count_seen: i32,
    pub file_count_compiled: i32,
    pub file_count_failed: i32,
    pub is_current_for_workspace: bool,
}

/// `GET /admin/compiles`: revisions, newest first, on the console's one list
/// contract (`oxy_surface_core::pagination`): a bare array and `Link: rel="next"` at
/// `offset + limit`. It over-fetches one row to know whether more exist, and
/// counts nothing, so it answers no `x-total-count`.
pub async fn list_compiles(
    scope: AdminScope,
    OriginalUri(uri): OriginalUri,
    Query(query): Query<ListQuery>,
) -> Result<Paged<CompileRow>, Response> {
    let db = connect().await?;
    let limit = u64::from(query.limit.unwrap_or(50).clamp(1, 200));
    let offset = query.offset.unwrap_or(0);

    let mut rows = history_query(&scope, &query)
        .offset(offset)
        .limit(limit + 1)
        .all(&db)
        .await
        .map_err(db_err)?;
    let more = trim_overfetch(&mut rows, limit);

    let current_for = current_revisions(&db, &rows).await.map_err(db_err)?;
    let out: Vec<CompileRow> = rows
        .into_iter()
        .map(|r| compile_row_from_model(r, &current_for))
        .collect();
    let next = offset.saturating_add(limit).to_string();
    Ok(pagination::page(out, more, &uri, &[("offset", next)]))
}

/// The history the caller may see, filtered and in a total order, before paging.
///
/// The id breaks ties: offset pages over a non-unique order can repeat a row on
/// two pages and skip another, and a batch compile starts revisions together.
fn history_query(scope: &AdminScope, query: &ListQuery) -> Select<entity::revisions::Entity> {
    let mut find = entity::revisions::Entity::find()
        .order_by_desc(entity::revisions::Column::StartedAt)
        .order_by_desc(entity::revisions::Column::RevisionId);
    if let Some(orgs) = scope.org_vec() {
        // The caller's grant scope, as the same subquery shape the `org_id`
        // filter below uses — in the query, so `limit` applies to what the
        // caller may see. A workspace with no org is in no bounded grant.
        let reachable = workspaces_where(entity::workspaces::Column::OrgId.is_in(orgs));
        find = find.filter(entity::revisions::Column::WorkspaceId.in_subquery(reachable));
    }
    if let Some(ws) = query.workspace_id {
        find = find.filter(entity::revisions::Column::WorkspaceId.eq(ws));
    }
    if let Some(org) = query.org_id {
        // Scope to revisions whose workspace belongs to this org. A subquery
        // keeps it one round trip and lets `limit` apply to the joined set.
        let org_workspaces = workspaces_where(entity::workspaces::Column::OrgId.eq(org));
        find = find.filter(entity::revisions::Column::WorkspaceId.in_subquery(org_workspaces));
    }
    if let Some(ref status) = query.status {
        find = find.filter(entity::revisions::Column::Status.eq(status.clone()));
    }
    find
}

/// The ids of the workspaces matching `condition`, as a subquery.
fn workspaces_where(
    condition: sea_orm::sea_query::SimpleExpr,
) -> sea_orm::sea_query::SelectStatement {
    entity::workspaces::Entity::find()
        .select_only()
        .column(entity::workspaces::Column::Id)
        .filter(condition)
        .into_query()
}

/// Which of these revisions their workspace serves as current. One read, bounded by
/// the page, so the `IN` list stays small.
async fn current_revisions(
    db: &sea_orm::DatabaseConnection,
    rows: &[entity::revisions::Model],
) -> Result<std::collections::HashSet<Uuid>, sea_orm::DbErr> {
    let workspace_ids: std::collections::BTreeSet<Uuid> =
        rows.iter().map(|r| r.workspace_id).collect();
    if workspace_ids.is_empty() {
        return Ok(Default::default());
    }
    let workspaces = entity::workspaces::Entity::find()
        .filter(entity::workspaces::Column::Id.is_in(workspace_ids))
        .all(db)
        .await?;
    Ok(workspaces
        .into_iter()
        .filter_map(|ws| ws.current_revision_id)
        .collect())
}

fn compile_row_from_model(
    r: entity::revisions::Model,
    current_for: &std::collections::HashSet<Uuid>,
) -> CompileRow {
    let started_at = r.started_at.with_timezone(&Utc);
    let finished_at = r.finished_at.map(|f| f.with_timezone(&Utc));
    let duration_ms = finished_at
        .map(|f| (f - started_at).num_milliseconds())
        .map(|d| d.max(0));
    CompileRow {
        revision_id: r.revision_id,
        workspace_id: r.workspace_id,
        git_sha: r.git_sha,
        branch: r.branch,
        status: r.status,
        kind: r.kind,
        owner_user_id: r.owner_user_id,
        compiler_version: r.compiler_version,
        schema_version: r.schema_version,
        started_at,
        finished_at,
        duration_ms,
        file_count_seen: r.file_count_seen,
        file_count_compiled: r.file_count_compiled,
        file_count_failed: r.file_count_failed,
        is_current_for_workspace: current_for.contains(&r.revision_id),
    }
}

// GET /admin/compiles/{revision_id}

/// One entity successfully written into a revision — the "which compiled" unit.
#[derive(Serialize, Debug)]
pub struct CompiledEntity {
    /// agent | view | topic | app | automation | verified_query | pipeline.
    pub kind: String,
    pub name: String,
    pub file_path: String,
}

#[derive(Serialize, Debug)]
pub struct CompileDetail {
    #[serde(flatten)]
    pub row: CompileRow,
    /// Full `error_summary` JSONB from the revisions row. Null on success — the
    /// "which did NOT compile" side: per-file `{path, kind, message}` failures.
    pub error_summary: Option<serde_json::Value>,
    /// Every entity successfully compiled into this revision (flat, by kind) —
    /// the "which DID compile" side, complementing `error_summary`.
    pub compiled_entities: Vec<CompiledEntity>,
}

pub async fn get_compile(
    scope: AdminScope,
    Path(revision_id): Path<Uuid>,
) -> Result<Json<CompileDetail>, Response> {
    let db = connect().await?;
    let not_found = || {
        error_body(
            StatusCode::NOT_FOUND,
            "not_found",
            Some(format!("revision {revision_id} not found")),
        )
    };
    let row = entity::revisions::Entity::find_by_id(revision_id)
        .one(&db)
        .await
        .map_err(db_err)?
        .ok_or_else(not_found)?;
    // A revision outside the caller's grant answers exactly what a missing one
    // does — same status, same body — so ids cannot be probed.
    scope
        .require_workspace(&db, row.workspace_id)
        .await
        .map_err(|status| match status {
            StatusCode::NOT_FOUND => not_found(),
            other => error_body(other, "scope_unreadable", None),
        })?;

    let workspace = entity::workspaces::Entity::find_by_id(row.workspace_id)
        .one(&db)
        .await
        .map_err(db_err)?;
    let mut current_for = std::collections::HashSet::new();
    if let Some(ws) = workspace
        && let Some(rid) = ws.current_revision_id
    {
        current_for.insert(rid);
    }

    let error_summary = row.error_summary.clone();
    let compiled_entities = collect_compiled_entities(&db, revision_id).await?;
    let cr = compile_row_from_model(row, &current_for);
    Ok(Json(CompileDetail {
        row: cr,
        error_summary,
        compiled_entities,
    }))
}

/// List every entity successfully compiled into `revision_id`, across all the
/// per-kind `*_definitions` tables — the "which compiled" side of the detail
/// view (`revisions.error_summary` carries the "which didn't").
async fn collect_compiled_entities(
    db: &sea_orm::DatabaseConnection,
    revision_id: Uuid,
) -> Result<Vec<CompiledEntity>, Response> {
    let mut out = Vec::new();
    macro_rules! collect {
        ($module:path, $kind:literal) => {{
            use $module as m;
            let rows = m::Entity::find()
                .filter(m::Column::RevisionId.eq(revision_id))
                .all(db)
                .await
                .map_err(db_err)?;
            out.extend(rows.into_iter().map(|r| CompiledEntity {
                kind: $kind.to_string(),
                name: r.name,
                file_path: r.file_path,
            }));
        }};
    }
    collect!(entity::agent_definitions, "agent");
    collect!(entity::semantic_views, "view");
    collect!(entity::semantic_topics, "topic");
    // No `app` kind: Data Apps are retired and nothing writes `app_definitions`
    // (the table stays until a revert-safe drop; internal-docs/legacy-removal.md).
    collect!(entity::automation_definitions, "automation");
    collect!(entity::airway_pipelines, "pipeline");

    // verified_queries has no `name` column — label it by file path.
    let vqs = entity::verified_queries::Entity::find()
        .filter(entity::verified_queries::Column::RevisionId.eq(revision_id))
        .all(db)
        .await
        .map_err(db_err)?;
    out.extend(vqs.into_iter().map(|r| CompiledEntity {
        kind: "verified_query".to_string(),
        name: r.file_path.clone(),
        file_path: r.file_path,
    }));

    Ok(out)
}

// POST /admin/compiles/run

/// Operator action: enqueue a Compile TaskSpec for the given
/// workspace. Used from the admin UI's "Run compile now" button. The
/// task lands in `agentic_task_queue` and is drained by the standard
/// worker fleet.
///
/// `promote` defaults to `false` — the operator can opt into promoting
/// the resulting revision to `workspaces.current_revision_id` (cloud
/// production uses this on the webhook path).
#[derive(Deserialize, Debug)]
pub struct RunCompileRequest {
    pub workspace_id: Uuid,
    #[serde(default)]
    pub git_sha: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub promote: bool,
    /// `working_copy` (default) or `git` — see [`CompileSource`].
    #[serde(default)]
    pub source: CompileSource,
}

#[derive(Serialize, Debug)]
pub struct RunCompileResponse {
    pub task_id: String,
    pub workspace_id: Uuid,
    pub promote: bool,
}

pub async fn run_compile_now(
    State(compile): State<oxy_compile::CompileHost>,
    scope: AdminScope,
    Json(req): Json<RunCompileRequest>,
) -> Result<Json<RunCompileResponse>, Response> {
    let db = connect().await?;

    // Make sure the workspace exists before we enqueue — otherwise
    // the worker will fail with a confusing FK violation when it
    // tries to insert the revisions row. The same read is the scope fence: a
    // workspace outside the caller's grant answers the 404 a missing one does.
    scope
        .require_workspace(&db, req.workspace_id)
        .await
        .map_err(|status| match status {
            StatusCode::NOT_FOUND => error_body(
                status,
                "workspace_not_found",
                Some(format!("workspace {} not found", req.workspace_id)),
            ),
            other => error_body(other, "scope_unreadable", None),
        })?;

    let via = source::CompileVia {
        db: &db,
        host: &compile,
    };
    let task_id = source::enqueue(
        via,
        req.source,
        req.workspace_id,
        req.git_sha.clone(),
        req.branch.clone(),
        req.promote,
        oxy_surface_core::pods::role_manifest::process_can_compile(),
    )
    .await?;

    Ok(Json(RunCompileResponse {
        task_id,
        workspace_id: req.workspace_id,
        promote: req.promote,
    }))
}

// Rollback: repoint a workspace at a prior good revision

#[derive(Serialize, Debug)]
pub struct PromoteResponse {
    pub revision_id: Uuid,
    pub workspace_id: Uuid,
}

/// Operator rollback lever: set `workspaces.current_revision_id` to an existing
/// `ready` `main` revision. Unlike the compile-time promote, this is
/// **unconditional** — it deliberately allows going *backwards* to a known-good
/// revision when a bad compile shipped. The target must already be compiled
/// (`ready`/`main`); its rows are retained until the retention window, so any
/// revision still in the timeline is promotable.
pub async fn promote_to_revision(
    scope: AdminScope,
    Path(revision_id): Path<Uuid>,
) -> Result<Json<PromoteResponse>, Response> {
    let db = connect().await?;
    match promote_one(&db, &scope, revision_id).await {
        Ok(workspace_id) => Ok(Json(PromoteResponse {
            revision_id,
            workspace_id,
        })),
        Err(PromoteError::NotFound) => Err(error_body(
            StatusCode::NOT_FOUND,
            "revision_not_found",
            Some(format!("revision {revision_id} not found")),
        )),
        Err(PromoteError::NotPromotable(msg)) => Err(error_body(
            StatusCode::BAD_REQUEST,
            "not_promotable",
            Some(msg),
        )),
        Err(PromoteError::ScopeUnreadable) => Err(error_body(
            StatusCode::INTERNAL_SERVER_ERROR,
            "scope_unreadable",
            None,
        )),
        Err(PromoteError::Db(e)) => Err(db_err(e)),
    }
}
