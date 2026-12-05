//! The two public lookups the customer-apps CI and `oxyc publish` read before a build.

use axum::Json;
use axum::extract::Path;
use axum::http::StatusCode;
use entity::prelude::{Organizations, Workspaces};
use oxy_platform::db::establish_connection;
use sea_orm::EntityTrait;
use uuid::Uuid;

use crate::admin::apps::dto::*;
use crate::admin::apps::ops::*;

// `pub`: the extracted `oxy-api-partner-console` surface publishes/unpublishes a
// client's app through these.
// `pub`, beside `publish_one`: whoever calls it says who records the audit row.

/// Public endpoint — returns the build-time config for an app by pretty
/// path. Read by the customer-apps CI workflow (and `just build`) before
/// running `pnpm build` so no per-app env config has to live in the
/// customer-apps repo.
///
/// Public on purpose: project_id, branch, and the slugs themselves are
/// not secrets — they're already in the URL. The data behind them is
/// gated by org membership at `/api/*`.
pub async fn get_build_config(
    Path((org_slug, app_slug)): Path<(String, String)>,
) -> Result<Json<BuildConfigResponse>, StatusCode> {
    let db = establish_connection()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let (org, row) = lookup_by_pretty_path(&db, &org_slug, &app_slug)
        .await?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(BuildConfigResponse {
        project_id: row.project_id,
        branch: row.branch,
        org_slug: org.slug,
        app_slug: row.slug,
    }))
}

/// Public endpoint — resolve the org slug for a workspace (project) id. Lets
/// `oxyc publish --project <uuid>` build from source without a hardcoded
/// `orgSlug`: a workspace belongs to exactly one org, so the org — and thus the
/// `/customer-apps/<org>/<app>/` base path — is inferred from the pinned
/// project. Public for the same reason as `get_build_config`: a project UUID and
/// its org slug already appear in URLs; the data behind them is gated by org
/// membership at `/api/*`.
pub async fn get_org_for_project(
    Path(project_id): Path<Uuid>,
) -> Result<Json<OrgForProjectResponse>, StatusCode> {
    let db = establish_connection()
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let ws = Workspaces::find_by_id(project_id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let org_id = ws.org_id.ok_or(StatusCode::NOT_FOUND)?;
    let org = Organizations::find_by_id(org_id)
        .one(&db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(Json(OrgForProjectResponse {
        project_id,
        org_slug: org.slug,
    }))
}
