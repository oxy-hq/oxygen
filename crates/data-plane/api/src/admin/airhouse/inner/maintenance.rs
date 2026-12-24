//! A workspace's tenant maintenance control: pause it with a reason, resume it,
//! or ask for it to be maintained first.
//!
//! `GET|PUT /admin/workspaces/{workspace_id}/airhouse/maintenance` and
//! `POST .../maintenance/run`. As with [`super::put_limits`], there is no router
//! here: [`crate::admin::airhouse`] declares the routes, fences them on the
//! workspace's org and audits the writes before delegating.
//!
//! The state lives in Airhouse; Oxy stores nothing. **Every engine answer maps to
//! one status** ([`answer_for`]):
//!
//! - 400: a bad value, with the reason.
//! - 404: this workspace has no tenant, or Airhouse does not know it.
//! - 409: the tenant is paused (a run), or is being removed.
//! - 501: this Airhouse build has no maintenance controls.
//! - 502: Airhouse refused Oxy's token, or did not answer sensibly.
//! - 503: Airhouse is not configured on this deployment.

use axum::http::StatusCode;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use uuid::Uuid;

use ::airhouse::admin::AirhouseAdminClient;
use ::airhouse::admin::maintenance::{MaintenanceError, Pause, TenantMaintenance, validate};

use super::limits::{LimitsFailure, client, tenant_id_of};

#[cfg(test)]
mod tests;

/// The body of a `PUT`. Unknown fields are refused. Who paused it is never taken
/// from the body: it is the staff member who made the request.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MaintenanceBody {
    pub paused: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub paused_until: Option<DateTime<Utc>>,
}

/// What a `PUT` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Change {
    Pause(Pause),
    Resume,
}

/// Read a body into a change, or say why it is not one. Nothing has been read or
/// sent yet, so a bad body is a 400 whatever the engine's state.
pub(super) fn change_of(
    body: MaintenanceBody,
    paused_by: &str,
    now: DateTime<Utc>,
) -> Result<Change, LimitsFailure> {
    let bad = |m: String| (StatusCode::BAD_REQUEST, m);
    if !body.paused {
        if body.reason.is_some() || body.paused_until.is_some() {
            return Err(bad(
                "reason and paused_until only apply with paused: true".into()
            ));
        }
        return Ok(Change::Resume);
    }
    let pause = Pause {
        reason: body.reason.unwrap_or_default(),
        paused_by: paused_by.to_string(),
        paused_until: body.paused_until,
    };
    validate(pause, now).map(Change::Pause).map_err(bad)
}

/// The one status and message each failure becomes: never a 500.
pub(super) fn answer_for(err: &MaintenanceError) -> LimitsFailure {
    match err {
        MaintenanceError::Invalid(m) => (StatusCode::BAD_REQUEST, m.clone()),
        MaintenanceError::TenantUnknown(m) => (
            StatusCode::NOT_FOUND,
            format!("Airhouse does not know this tenant ({m})."),
        ),
        MaintenanceError::NoRoute => (
            StatusCode::NOT_IMPLEMENTED,
            "Not available on this Airhouse build.".into(),
        ),
        MaintenanceError::Paused => (StatusCode::CONFLICT, "Paused, resume first.".into()),
        MaintenanceError::Unauthorized | MaintenanceError::Forbidden => (
            StatusCode::BAD_GATEWAY,
            "Airhouse refused Oxy's admin token. AIRHOUSE_ADMIN_TOKEN must be the same \
             value on Oxy and on Airhouse."
                .into(),
        ),
        MaintenanceError::Upstream(m) => (
            StatusCode::BAD_GATEWAY,
            format!("Could not reach Airhouse: {m}"),
        ),
    }
}

/// The workspace's tenant maintenance state.
pub async fn get_maintenance(workspace_id: Uuid) -> Result<TenantMaintenance, LimitsFailure> {
    let tenant = tenant_id_of(workspace_id).await?;
    read_maintenance(&client()?, &tenant).await
}

/// Pause or resume. The caller has been fenced to the workspace's org.
pub async fn put_maintenance(
    workspace_id: Uuid,
    body: MaintenanceBody,
    paused_by: &str,
) -> Result<TenantMaintenance, LimitsFailure> {
    let change = change_of(body, paused_by, Utc::now())?;
    let tenant = tenant_id_of(workspace_id).await?;
    apply(&client()?, &tenant, change).await
}

/// Ask for the workspace's tenant to be maintained first.
pub async fn run_maintenance(workspace_id: Uuid) -> Result<TenantMaintenance, LimitsFailure> {
    let tenant = tenant_id_of(workspace_id).await?;
    request_run(&client()?, &tenant).await
}

/// [`get_maintenance`] against a known tenant and client: no database.
pub(super) async fn read_maintenance(
    client: &AirhouseAdminClient,
    tenant: &str,
) -> Result<TenantMaintenance, LimitsFailure> {
    client
        .tenant_maintenance(tenant)
        .await
        .map_err(|e| answer_for(&e))
}

/// [`put_maintenance`] against a known tenant and client.
pub(super) async fn apply(
    client: &AirhouseAdminClient,
    tenant: &str,
    change: Change,
) -> Result<TenantMaintenance, LimitsFailure> {
    match change {
        Change::Pause(pause) => client.pause_tenant_maintenance(tenant, pause).await,
        Change::Resume => client.resume_tenant_maintenance(tenant).await,
    }
    .map_err(|e| answer_for(&e))
}

/// [`run_maintenance`] against a known tenant and client.
pub(super) async fn request_run(
    client: &AirhouseAdminClient,
    tenant: &str,
) -> Result<TenantMaintenance, LimitsFailure> {
    client
        .run_tenant_maintenance(tenant)
        .await
        .map_err(|e| answer_for(&e))
}
