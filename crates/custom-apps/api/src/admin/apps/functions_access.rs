//! The switch that stops one custom app's functions (G3): the per-app twin
//! of the org's `pause_app_functions` flag, for an incident that one app
//! causes.
//!
//! `GET /api/customer-apps/{id}/functions-access` reads `apps.functions_paused`;
//! `PUT` sets it. While it is on, every run of the app's functions is refused
//! at admission (`FunctionsPaused`, a `503` with `Retry-After`: a call, a
//! schedule, a queued run), and its webhook deliveries are answered `503`
//! before they are queued, so a provider retries them once it is off. Runbook:
//! `internal-docs/feature-flags.md`, "Kill switches".
//!
//! Both sit behind the console nest's staff layers and read or write Oxy's
//! Postgres alone (FleetOk). The PUT refuses a sandbox agent token
//! ([`RefuseSandboxAgent`]) and a publish token, as the model-calls switch
//! does, writes one audit row, `app.functions_access_changed`, with the value
//! before and after, and writes nothing when the value is unchanged. It drops
//! this replica's cached resolution of the app; another replica's expires
//! within `CACHE_TTL` (60 s), the `Retry-After` a refusal asks for.

use axum::extract::Path;
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::Utc;
use entity::apps;
use entity::prelude::Apps;
use oxy_authn::types::AppPublishTokenAuth;
use oxy_platform::db::establish_connection;
use oxy_surface_core::agent_refusal::RefuseSandboxAgent;
use oxy_surface_core::audit::{self, AuditEntry, RequestActor};
use sea_orm::{ActiveModelTrait, ActiveValue, DatabaseConnection, EntityTrait};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::dto::ApiErr;
use super::ops::{api_err, internal};

/// The audit action of a change to the switch.
pub const FUNCTIONS_ACCESS_CHANGED: &str = "app.functions_access_changed";

#[derive(Debug, Deserialize)]
pub struct FunctionsAccessRequest {
    pub paused: bool,
}

#[derive(Debug, Serialize, PartialEq)]
pub struct FunctionsAccessResponse {
    pub paused: bool,
}

async fn app_of(db: &DatabaseConnection, id: Uuid) -> Result<apps::Model, ApiErr> {
    Apps::find_by_id(id)
        .one(db)
        .await
        .map_err(internal)?
        .ok_or_else(|| api_err(StatusCode::NOT_FOUND, "App not found."))
}

/// `GET /api/customer-apps/{id}/functions-access`: the switch as it is.
pub async fn get_functions_access(
    Path(id): Path<Uuid>,
) -> Result<Json<FunctionsAccessResponse>, ApiErr> {
    let db = establish_connection().await.map_err(internal)?;
    let app = app_of(&db, id).await?;
    Ok(Json(FunctionsAccessResponse {
        paused: app.functions_paused,
    }))
}

/// `PUT /api/customer-apps/{id}/functions-access`: the switch as it now is.
pub async fn set_functions_access(
    _: RefuseSandboxAgent,
    actor: RequestActor,
    marker: Option<Extension<AppPublishTokenAuth>>,
    Path(id): Path<Uuid>,
    Json(req): Json<FunctionsAccessRequest>,
) -> Result<Json<FunctionsAccessResponse>, ApiErr> {
    if marker.is_some() {
        return Err(api_err(
            StatusCode::FORBIDDEN,
            "a publish token cannot pause or resume an app's functions: sign in as a person",
        ));
    }
    let db = establish_connection().await.map_err(internal)?;
    let paused = set_paused(&db, &actor, id, req.paused).await?;
    Ok(Json(FunctionsAccessResponse { paused }))
}

/// Set the switch to `paused` and audit the change; nothing when it already
/// is.
async fn set_paused(
    db: &DatabaseConnection,
    actor: &RequestActor,
    id: Uuid,
    paused: bool,
) -> Result<bool, ApiErr> {
    let app = app_of(db, id).await?;
    let before = app.functions_paused;
    if before == paused {
        return Ok(paused);
    }
    let (org_id, label) = (app.org_id, format!("{} ({})", app.name, app.slug));
    let mut active: apps::ActiveModel = app.into();
    active.functions_paused = ActiveValue::Set(paused);
    active.updated_at = ActiveValue::Set(Utc::now().fixed_offset());
    active.update(db).await.map_err(|e| {
        tracing::error!("functions switch of app {id} not saved: {e}");
        internal(e)
    })?;
    crate::custom_apps_cache::invalidate_app_resolution_cache_for_app(id);
    audit::record_best_effort(
        db,
        AuditEntry::for_request(actor, FUNCTIONS_ACCESS_CHANGED)
            .org(org_id)
            .target("app", id.to_string(), label)
            .change(json!({ "paused": before }), json!({ "paused": paused })),
    )
    .await;
    Ok(paused)
}
