//! `/orgs/{org_id}/apps/{app_id}/access` — the ORG's own view of who may
//! open one of its custom apps.
//!
//! This is the control plane the enforcement engine has been waiting for.
//! `apps.visibility` and `app_members` shipped with `Ring::AppAccess` in m20260722,
//! but nothing in the product could write either — every `ActiveModel` left
//! `visibility` `NotSet`. These handlers are the trigger on that gun.
//!
//! Behavior lives in [`super::service`]; this file is the org surface's gate plus
//! two thin handlers. The Oxy admin panel and the partner console reach the same
//! service through their own gates — see that module's header for why the three
//! cannot share one route.

use axum::{Json, extract::Path, http::StatusCode};
use oxy_access::role_guards::OrgAdmin;
use oxy_platform::db::establish_connection;
use uuid::Uuid;

use oxy_tenancy::org_teams::audience::{AudienceDto, read_audience};
use oxy_tenancy::org_teams::role_map::{RoleMapDto, read_role_map};

use super::audit;
use super::dto::{AppAccessDto, AppAccessSummaryDto, SetAppAccessRequest};
use super::handlers::enforce_team_manage;
use super::service;

/// `GET /orgs/{org_id}/apps` — every app in the org with its visibility
/// and grant count, for the org's "who can open what" settings list.
///
/// Deliberately NOT the launcher's list: that one is filtered to what the VIEWER
/// may open, which is the opposite of what an admin managing access needs to see.
pub async fn list_org_apps(
    OrgAdmin(ctx): OrgAdmin,
    actor: oxy_surface_core::audit::RequestActor,
) -> Result<Json<Vec<AppAccessSummaryDto>>, StatusCode> {
    let db = establish_connection().await.map_err(service::db_err)?;
    enforce_team_manage(&db, &crate::caller_of(&actor), ctx.org.id).await?;
    Ok(Json(
        service::list_org_apps_with_access(&db, ctx.org.id).await?,
    ))
}

/// `GET /orgs/{org_id}/apps/{app_id}/access`
pub async fn get_app_access(
    OrgAdmin(ctx): OrgAdmin,
    actor: oxy_surface_core::audit::RequestActor,
    Path((_org_id, app_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<AppAccessDto>, StatusCode> {
    let db = establish_connection().await.map_err(service::db_err)?;
    enforce_team_manage(&db, &crate::caller_of(&actor), ctx.org.id).await?;
    let app = service::load_app_in_org(&db, ctx.org.id, app_id).await?;
    Ok(Json(service::read_access(&db, &app).await?))
}

/// `GET /orgs/{org_id}/apps/{app_id}/audience` — who can open the app, and
/// through what. Gated as the grant list is: the people it names are the same.
pub async fn get_app_audience(
    OrgAdmin(ctx): OrgAdmin,
    actor: oxy_surface_core::audit::RequestActor,
    Path((_org_id, app_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<AudienceDto>, StatusCode> {
    let db = establish_connection().await.map_err(service::db_err)?;
    enforce_team_manage(&db, &crate::caller_of(&actor), ctx.org.id).await?;
    let app = service::load_app_in_org(&db, ctx.org.id, app_id).await?;
    Ok(Json(read_audience(&db, &app).await?))
}

/// `GET /orgs/{org_id}/role-map`: every person's org role, workspace role, teams
/// and role on each app, with the reason for each. (`/roles` is taken: the
/// operating graph's positions answer there.) It names the people and
/// grants the access routes above name, for all the org's apps at once, so it
/// is gated as they are. The org is the context's, never the path's.
pub async fn get_org_role_map(
    OrgAdmin(ctx): OrgAdmin,
    actor: oxy_surface_core::audit::RequestActor,
) -> Result<Json<RoleMapDto>, StatusCode> {
    let db = establish_connection().await.map_err(service::db_err)?;
    enforce_team_manage(&db, &crate::caller_of(&actor), ctx.org.id).await?;
    Ok(Json(read_role_map(&db, ctx.org.id).await?))
}

/// `PUT /orgs/{org_id}/apps/{app_id}/access`
pub async fn set_app_access(
    OrgAdmin(ctx): OrgAdmin,
    axum::Extension(caches): crate::Caches,
    actor: oxy_surface_core::audit::RequestActor,
    Path((_org_id, app_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<SetAppAccessRequest>,
) -> Result<Json<AppAccessDto>, StatusCode> {
    let db = establish_connection().await.map_err(service::db_err)?;
    enforce_team_manage(&db, &crate::caller_of(&actor), ctx.org.id).await?;
    let app = service::load_app_in_org(&db, ctx.org.id, app_id).await?;
    let label = format!("{} ({})", app.name, app.slug);
    let (out, change) = service::write_access(&db, &app, actor.id, &req, &*caches).await?;

    // Both other doors onto `write_access` record; this one is the door the
    // launcher's Access button opens, so it is the likeliest of the three — and it
    // is reachable by Oxy staff, whom `OrgAdmin` admits through a synthesized Owner
    // membership. `audit::record` reads that off the context and files the write
    // under the same `admin.` name the admin console uses.
    audit::record_app_access_change(&db, &ctx, &actor, ("app", app_id, label), &change).await;
    Ok(Json(out))
}
