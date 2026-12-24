//! A workspace's Airhouse tenant limits: what a tenant's statements run under,
//! and the three it can be held to (concurrent statements, seconds per
//! statement, rows per result).
//!
//! `GET` and `PUT /admin/workspaces/{workspace_id}/airhouse/limits`. Like
//! [`super::rotate_sa`], there is no router here: [`crate::admin::airhouse`]
//! declares the routes, fences them on the workspace's org and audits the
//! write before delegating.
//!
//! The limits live in Airhouse (`/admin/v1/tenants/{id}/limits`); Oxy stores
//! nothing. Oxy checks the engine's absolute bounds before it sends, so a
//! value the engine would refuse never leaves Oxy. The engine's own refusal
//! still comes through when the two disagree (its deployment's ceiling).
//!
//! **Every engine answer maps to one status** ([`answer_for`]), so the console
//! tells an old engine from a bad value from an engine that is down:
//!
//! - 400: a bad value, with the reason.
//! - 404: this workspace has no tenant, or Airhouse does not know it.
//! - 409: the tenant is being removed.
//! - 501: this Airhouse version has no per-tenant limits.
//! - 502: Airhouse refused Oxy's token, or did not answer sensibly.
//! - 503: Airhouse is not configured on this deployment.

use axum::http::StatusCode;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::Deserialize;
use uuid::Uuid;

use ::airhouse::admin::AirhouseAdminClient;
use ::airhouse::admin::limits::{LimitOverrides, LimitsError, TenantLimits, validate};
use ::airhouse::entity::tenants::{Column, Entity, TenantStatus};

#[cfg(test)]
mod tests;

pub type LimitsFailure = (StatusCode, String);

/// The body of a `PUT`. Unknown fields are refused, as the engine refuses
/// them, so a misspelt limit is an error and not a silently dropped one.
#[derive(Debug, Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LimitsBody {
    #[serde(default)]
    pub max_concurrent_queries: Option<i64>,
    #[serde(default)]
    pub query_timeout_secs: Option<i64>,
    #[serde(default)]
    pub max_result_rows: Option<i64>,
}

impl From<LimitsBody> for LimitOverrides {
    fn from(b: LimitsBody) -> Self {
        Self {
            max_concurrent_queries: b.max_concurrent_queries,
            query_timeout_secs: b.query_timeout_secs,
            max_result_rows: b.max_result_rows,
        }
    }
}

/// What a successful `PUT` did: the engine's answer, and the override it
/// replaced, for the audit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitsChange {
    pub previous: LimitOverrides,
    pub now: TenantLimits,
}

/// The one status and message each limits failure becomes. Total: a refusal is
/// never folded into a 500.
pub(super) fn answer_for(err: &LimitsError) -> LimitsFailure {
    match err {
        LimitsError::Invalid(m) => (StatusCode::BAD_REQUEST, m.clone()),
        LimitsError::TenantUnknown(m) => (
            StatusCode::NOT_FOUND,
            format!("Airhouse does not know this tenant ({m})."),
        ),
        LimitsError::NoRoute => (
            StatusCode::NOT_IMPLEMENTED,
            "This Airhouse version has no per-tenant limits.".into(),
        ),
        LimitsError::Unauthorized | LimitsError::Forbidden => (
            StatusCode::BAD_GATEWAY,
            "Airhouse refused Oxy's admin token. AIRHOUSE_ADMIN_TOKEN must be the same \
             value on Oxy and on Airhouse."
                .into(),
        ),
        LimitsError::Upstream(m) => (
            StatusCode::BAD_GATEWAY,
            format!("Could not reach Airhouse: {m}"),
        ),
    }
}

/// The Airhouse tenant id of a workspace, for a read or a write. A workspace
/// with no tenant is a 404, a tenant on its way out a 409: neither is a
/// question for Airhouse.
pub(super) async fn tenant_id_of(workspace_id: Uuid) -> Result<String, LimitsFailure> {
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(internal)?;
    let row = Entity::find()
        .filter(Column::WorkspaceId.eq(workspace_id))
        .one(&db)
        .await
        .map_err(internal)?;
    tenant_of_row(row.map(|r| (r.airhouse_tenant_id, r.status)))
}

/// [`tenant_id_of`] once the row is read.
pub(super) fn tenant_of_row(row: Option<(String, TenantStatus)>) -> Result<String, LimitsFailure> {
    match row {
        None => Err((
            StatusCode::NOT_FOUND,
            "This workspace has no Airhouse tenant yet.".into(),
        )),
        Some((_, TenantStatus::PendingDelete)) => Err((
            StatusCode::CONFLICT,
            "This workspace's Airhouse tenant is being removed.".into(),
        )),
        Some((id, _)) => Ok(id),
    }
}

pub(super) fn internal(e: impl std::fmt::Display) -> LimitsFailure {
    tracing::error!("airhouse limits: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
}

pub(super) fn client() -> Result<AirhouseAdminClient, LimitsFailure> {
    ::airhouse::config::admin_client().ok_or((
        StatusCode::SERVICE_UNAVAILABLE,
        "Airhouse is not configured on this deployment".into(),
    ))
}

/// The workspace's tenant limits.
pub async fn get_limits(workspace_id: Uuid) -> Result<TenantLimits, LimitsFailure> {
    let tenant = tenant_id_of(workspace_id).await?;
    read_limits(&client()?, &tenant).await
}

/// Replace the workspace's override. The caller has been fenced to its org.
pub async fn put_limits(
    workspace_id: Uuid,
    overrides: LimitOverrides,
) -> Result<LimitsChange, LimitsFailure> {
    // Oxy's own bounds first: a bad value is a 400 with nothing read or sent.
    validate(&overrides).map_err(|m| answer_for(&LimitsError::Invalid(m)))?;
    let tenant = tenant_id_of(workspace_id).await?;
    replace_limits(&client()?, &tenant, overrides).await
}

/// [`get_limits`] against a known tenant and client: no database.
pub(super) async fn read_limits(
    client: &AirhouseAdminClient,
    tenant: &str,
) -> Result<TenantLimits, LimitsFailure> {
    client
        .tenant_limits(tenant)
        .await
        .map_err(|e| answer_for(&e))
}

/// [`put_limits`] against a known tenant and client: the previous override is
/// read first (it is what the audit row records), then replaced.
pub(super) async fn replace_limits(
    client: &AirhouseAdminClient,
    tenant: &str,
    overrides: LimitOverrides,
) -> Result<LimitsChange, LimitsFailure> {
    let before = read_limits(client, tenant).await?;
    let now = client
        .set_tenant_limits(tenant, &overrides)
        .await
        .map_err(|e| answer_for(&e))?;
    Ok(LimitsChange {
        previous: before.overrides,
        now,
    })
}
