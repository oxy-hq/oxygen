//! Workspace previews API — staff only (`WorkspacePreviewer`). Mounted under
//! `/api/{workspace_id}/previews` behind the workspace access check.
//!
//! * `GET    /previews`                    → `{"items":[…]}` — FleetOk
//! * `POST   /previews` `{"branch":"x"}`   → 202 `{"item":{…}}` — FleetOk
//! * `POST   /previews/refresh?branch=x`   → 202 `{"item":{…}}` — FleetOk
//! * `DELETE /previews?branch=x`           → 204 — FleetOk
//! * `GET    /previews/checks?branch=x`    → `{branch, revision_id, status, error, pipelines}`
//!   — FleetOk: the Airway change check of the preview's current revision
//! * `POST   /previews/runs` `{branch, kind, ref, variables | window, resources}` → 202
//!   `{run_id, state}` — a procedure dry run or an Airway sample
//! * `GET    /previews/runs?branch=x`      → `[RunSummary]`, newest first
//! * `GET    /previews/runs/{run_id}`      → `RunSummary` + `{agentic_run_id, error, steps}`
//!   — all FleetOk, all `404 preview_runs_disabled` without `OXY_PREVIEW_RUNS`
//!   (`server::previews::runs`)
//! * `GET    /previews/sources`            → `[SourceItem]`
//! * `PUT    /previews/sources` `{pipeline, environment, overrides}` → `SourceItem` — the
//!   sandbox company an Airway sample of a QuickBooks pipeline runs against
//!   (`server::previews::sources`); FleetOk, not gated by the flag
//!
//! A refused request answers `{"code":…,"message":…}`: `400` for a bad name,
//! the default branch or an unknown branch; `409 cannot_compile` when the
//! staging compile refuses (uncommitted changes in the branch's worktree; or a
//! branch that is not on GitHub, asked of a pod with no working copy — then
//! with a `"reason"` beside the code, such as `branch_not_pushed`);
//! `503 github_unavailable` when GitHub did not say where the branch is;
//! `404 preview_not_found` for refreshing one that does not exist.
//!
//! Create and refresh compile a branch that is on GitHub from the commit
//! GitHub has, so any pod serves them. A branch GitHub does not have is the
//! `409` above (single-process mode still compiles it from the directory).

use axum::Json;
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use oxy_authn::extractor::AuthenticatedUserExtractor;
use serde::{Deserialize, Serialize};

use crate::checks::ChecksResponse;
use crate::runs::{self as runs, RunDetail, RunRequestError, RunSummary, SubmitRun, Submitted};
use crate::service::{self, PreviewItem, PreviewRequest, PreviewRequestError};
use oxy_previews::sources::{self, PutSource, SourceItem, SourceRequestError};
use oxy_server_authz::role_guards::WorkspacePreviewer;

#[derive(Serialize)]
pub struct PreviewList {
    pub items: Vec<PreviewItem>,
}

#[derive(Serialize)]
pub struct PreviewResponse {
    pub item: PreviewItem,
}

/// `POST /previews`. A request this pod sends on to the node with the working
/// copy is rebuilt from these fields ([`create_preview`]), not from the bytes
/// that arrived: a field added here has to be added there, or it is dropped
/// on the hop.
#[derive(Deserialize)]
pub struct CreatePreviewBody {
    pub branch: String,
}

#[derive(Deserialize)]
pub struct BranchParam {
    pub branch: String,
}

/// A refusal in the contract's shape.
pub struct PreviewApiError(StatusCode, &'static str, String, Option<&'static str>);

impl From<PreviewRequestError> for PreviewApiError {
    fn from(e: PreviewRequestError) -> Self {
        let status = e.status();
        if status.is_server_error() {
            tracing::error!(error = %e, "previews API failed");
        }
        Self(status, e.code(), e.to_string(), e.reason())
    }
}

impl From<RunRequestError> for PreviewApiError {
    fn from(e: RunRequestError) -> Self {
        let status = e.status();
        if status.is_server_error() {
            tracing::error!(error = %e, "previews runs API failed");
        }
        Self(status, e.code(), e.to_string(), None)
    }
}

impl From<SourceRequestError> for PreviewApiError {
    fn from(e: SourceRequestError) -> Self {
        let status = e.status();
        if status.is_server_error() {
            tracing::error!(error = %e, "previews sources API failed");
        }
        Self(status, e.code(), e.to_string(), None)
    }
}

impl IntoResponse for PreviewApiError {
    fn into_response(self) -> Response {
        let mut body = serde_json::json!({ "code": self.1, "message": self.2 });
        // Only where one code covers several causes a client would act on
        // differently: why this pod cannot compile the branch.
        if let Some(reason) = self.3 {
            body["reason"] = reason.into();
        }
        (self.0, Json(body)).into_response()
    }
}

async fn db() -> Result<sea_orm::DatabaseConnection, PreviewApiError> {
    oxy_platform::db::establish_connection().await.map_err(|e| {
        tracing::error!(error = %e, "previews API: database unavailable");
        PreviewApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "unavailable",
            "database temporarily unavailable".into(),
            None,
        )
    })
}

async fn one(
    db: &sea_orm::DatabaseConnection,
    row: entity::workspace_previews::Model,
) -> Result<PreviewResponse, PreviewApiError> {
    let item = service::items(db, vec![row])
        .await?
        .pop()
        .ok_or_else(|| PreviewRequestError::Internal("no preview to serve".into()))?;
    Ok(PreviewResponse { item })
}

/// List the branches staff are previewing, most recently touched first, each
/// with where its staging revision stands.
pub async fn list_previews(
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
) -> Result<Json<PreviewList>, PreviewApiError> {
    let db = db().await?;
    let rows = oxy_previews::store::list(&db, ws.id)
        .await
        .map_err(PreviewRequestError::from)?;
    Ok(Json(PreviewList {
        items: service::items(&db, rows).await?,
    }))
}

/// The preview a create or refresh recorded, or the refusal with its reason.
/// A branch GitHub does not have is refused: nothing is sent on to a Factory.
async fn staged(
    db: &sea_orm::DatabaseConnection,
    outcome: Result<entity::workspace_previews::Model, PreviewRequestError>,
) -> Result<Response, PreviewApiError> {
    match outcome {
        Ok(row) => Ok((StatusCode::ACCEPTED, Json(one(db, row).await?)).into_response()),
        Err(refusal) => Err(refusal.into()),
    }
}

/// Preview a branch: compile its head into a staging revision (or reuse the
/// ready one for that commit).
pub async fn create_preview(
    State(ports): State<crate::state::PreviewPorts>,
    _: WorkspacePreviewer,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Extension(ws): Extension<entity::workspaces::Model>,
    Json(body): Json<CreatePreviewBody>,
) -> Result<Response, PreviewApiError> {
    let db = db().await?;
    let created = service::create(&PreviewRequest {
        db: &db,
        compile: &ports.compile_host,
        run_queue: ports.run_queue.as_ref(),
        workspace: &ws,
        branch: body.branch.trim(),
        requested_by: user.id,
    })
    .await;
    staged(&db, created).await
}

/// Move a preview to its branch's current head.
pub async fn refresh_preview(
    State(ports): State<crate::state::PreviewPorts>,
    _: WorkspacePreviewer,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Extension(ws): Extension<entity::workspaces::Model>,
    Query(q): Query<BranchParam>,
) -> Result<Response, PreviewApiError> {
    let db = db().await?;
    let refreshed = service::refresh(&PreviewRequest {
        db: &db,
        compile: &ports.compile_host,
        run_queue: ports.run_queue.as_ref(),
        workspace: &ws,
        branch: q.branch.trim(),
        requested_by: user.id,
    })
    .await;
    staged(&db, refreshed).await
}

/// Stop listing a preview. Its revisions age out under staging retention.
pub async fn delete_preview(
    State(ports): State<crate::state::PreviewPorts>,
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
    Query(q): Query<BranchParam>,
) -> Result<StatusCode, PreviewApiError> {
    let db = db().await?;
    service::delete(&db, ports.run_queue.as_ref(), ws.id, q.branch.trim()).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The Airway change check of a preview: each `.airway.yml` the branch changed,
/// and whether merging it needs a Reset schema. `pending` with no pipelines
/// until the check of the preview's current revision has run.
pub async fn get_checks(
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
    Query(q): Query<BranchParam>,
) -> Result<Json<ChecksResponse>, PreviewApiError> {
    let db = db().await?;
    Ok(Json(service::checks(&db, ws.id, q.branch.trim()).await?))
}

#[derive(Deserialize)]
pub struct RunPath {
    pub run_id: String,
}

/// Every runs route answers 404 while `OXY_PREVIEW_RUNS` is off.
fn runs_gate() -> Result<(), PreviewApiError> {
    if runs::runs_enabled() {
        Ok(())
    } else {
        Err(RunRequestError::Disabled.into())
    }
}

/// Queue a held dry run of a procedure on a previewed branch.
pub async fn start_run(
    State(ports): State<crate::state::PreviewPorts>,
    _: WorkspacePreviewer,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Extension(ws): Extension<entity::workspaces::Model>,
    Json(body): Json<SubmitRun>,
) -> Result<(StatusCode, Json<Submitted>), PreviewApiError> {
    runs_gate()?;
    let db = db().await?;
    let submitted = runs::submit(&db, ports.run_queue.as_ref(), ws.id, user.id, body).await?;
    Ok((StatusCode::ACCEPTED, Json(submitted)))
}

/// A branch's held runs, newest first.
pub async fn list_runs(
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
    Query(q): Query<BranchParam>,
) -> Result<Json<Vec<RunSummary>>, PreviewApiError> {
    runs_gate()?;
    let db = db().await?;
    Ok(Json(runs::list(&db, ws.id, q.branch.trim()).await?))
}

/// One held run, with each step and what it would have written.
pub async fn get_run(
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
    Path(p): Path<RunPath>,
) -> Result<Json<RunDetail>, PreviewApiError> {
    runs_gate()?;
    let db = db().await?;
    Ok(Json(runs::get(&db, ws.id, &p.run_id).await?))
}

/// The sandbox companies registered for Airway samples of rotate-on-use
/// (QuickBooks) pipelines.
pub async fn list_sources(
    _: WorkspacePreviewer,
    Extension(ws): Extension<entity::workspaces::Model>,
) -> Result<Json<Vec<SourceItem>>, PreviewApiError> {
    let db = db().await?;
    Ok(Json(sources::list(&db, ws.id).await?))
}

/// Register (or replace) a pipeline's sandbox company. Refuses production's
/// vars and realm, and a var another pipeline's sandbox already rotates.
pub async fn put_source(
    _: WorkspacePreviewer,
    AuthenticatedUserExtractor(user): AuthenticatedUserExtractor,
    Extension(ws): Extension<entity::workspaces::Model>,
    Json(body): Json<PutSource>,
) -> Result<Json<SourceItem>, PreviewApiError> {
    let db = db().await?;
    Ok(Json(sources::save(&db, ws.id, user.id, body).await?))
}
