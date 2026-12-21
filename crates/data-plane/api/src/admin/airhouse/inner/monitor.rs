//! `GET /admin/airhouse/monitor/...`: the console's pages, answered from
//! Airhouse's versioned monitoring API (`/api/v1`). Where `stats` answers one
//! question in one body, these split it so each page reads only what it shows.
//!
//! - `/monitor`: totals, traffic, history and findings ([`overview`]).
//! - `/monitor/tenants`, `/monitor/tenants/{id}` ([`tenants`], [`detail`]).
//! - `/monitor/activity`, `/monitor/pods`, `/monitor/maintenance`.
//!
//! Every request reads Airhouse live and stores nothing. Each read fails on its
//! own, and a read that failed is a named [`Source`](super::stats::Source), never
//! a zero. For an Airhouse without `/api/v1` the overview answers `api: "legacy"`
//! and reads nothing else: the console then shows the earlier page, which reads
//! `/admin/airhouse/stats` itself.
//!
//! Every merge, ordering and finding rule is a pure function ([`merge`],
//! [`findings`], [`history`], [`fleet`]); the endpoint modules only read and
//! hand the values to them. Tenants the caller may not see are removed in one
//! place, [`common::Scope`].

mod activity;
mod cancel;
mod common;
mod detail;
mod diagnosis;
mod findings;
mod fleet;
mod history;
mod maintenance;
mod merge;
mod overview;
mod pods;
mod tenants;

#[cfg(test)]
mod amendment_tests;
#[cfg(test)]
mod cost_tests;
#[cfg(test)]
mod findings_tests;
#[cfg(test)]
mod merge_tests;
#[cfg(test)]
mod page_tests;
#[cfg(test)]
mod scope_tests;
#[cfg(test)]
mod tests;

use axum::extract::Json;
use axum::http::StatusCode;
use chrono::Utc;
use oxy_platform::db::establish_connection;
use tracing::error;
use uuid::Uuid;

use self::common::{Ctx, Scope};
use super::stats::{Owner, owners};

pub use activity::ActivityPage;
pub use cancel::{
    CancelError, CancelRequest, Cancelled, TenantOwner, cancel_statement, tenant_owner,
};
pub use detail::TenantPage;
pub use diagnosis::{
    Diagnosis, DiagnosisAction, DiagnosisRequest, DiagnosisState, PodDiagnosis, PodOutcome,
    get_diagnosis, start_diagnosis, stop_diagnosis,
};
pub use maintenance::MaintenancePage;
pub use overview::OverviewPage;
pub use pods::PodsPage;
pub use tenants::TenantsPage;

/// Oxy's tenants and who owns them, for naming and for scope.
async fn load_owners() -> Result<std::collections::HashMap<String, Owner>, StatusCode> {
    let db = establish_connection().await.map_err(|e| {
        error!("airhouse monitor: connect: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    owners(&db).await.map_err(|e| {
        error!("airhouse monitor: load tenant owners: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })
}

/// Which part of the overview to read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverviewPart {
    /// Everything the page shows.
    #[default]
    All,
    /// Only what the data-plane pods answer, which takes about as long as the
    /// slowest pod. The control plane's reports can take many times that, so
    /// the page reads this first and draws it while the full answer is read.
    Pods,
}

/// `scope` is the orgs the caller may see, `None` for unbounded.
pub async fn monitor_overview(
    scope: Option<&[Uuid]>,
    part: OverviewPart,
) -> Result<Json<OverviewPage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Ok(Json(overview::not_configured(now)));
    };
    let owners = load_owners().await?;
    let scope_view = Scope::new(&owners, scope);
    let page = match part {
        OverviewPart::Pods => match overview::read_pods_part(&ctx).await {
            Some(r) => overview::assemble_pods_part(&r, &scope_view, now),
            None => overview::legacy(now),
        },
        OverviewPart::All => match overview::read(&ctx, &scope_view).await {
            overview::Read::V1(r) => overview::assemble(&r, &scope_view, now),
            overview::Read::Legacy => overview::legacy(now),
        },
    };
    Ok(Json(page))
}

pub async fn monitor_tenants(scope: Option<&[Uuid]>) -> Result<Json<TenantsPage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Ok(Json(tenants::not_configured(now)));
    };
    let owners = load_owners().await?;
    let r = tenants::read(&ctx).await;
    Ok(Json(tenants::assemble(
        &r,
        &Scope::new(&owners, scope),
        now,
    )))
}

/// 404 when the tenant is unknown to both Airhouse and Oxy, or outside the
/// caller's scope: a caller must not learn that a tenant exists.
pub async fn monitor_tenant(
    tenant_id: &str,
    scope: Option<&[Uuid]>,
) -> Result<Json<TenantPage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Err(StatusCode::NOT_FOUND);
    };
    let owners = load_owners().await?;
    let scope_view = Scope::new(&owners, scope);
    if !scope_view.visible(tenant_id) {
        return Err(StatusCode::NOT_FOUND);
    }
    let r = detail::read(&ctx, tenant_id).await;
    detail::assemble(&r, tenant_id, &scope_view, now)
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

pub async fn monitor_activity(scope: Option<&[Uuid]>) -> Result<Json<ActivityPage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Ok(Json(activity::not_configured(now)));
    };
    let owners = load_owners().await?;
    let r = activity::read(&ctx).await;
    Ok(Json(activity::assemble(
        &r,
        &Scope::new(&owners, scope),
        now,
    )))
}

/// Pod counters are not tenant data, so there is no scope to apply.
pub async fn monitor_pods() -> Result<Json<PodsPage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Ok(Json(pods::not_configured(now)));
    };
    let r = pods::read(&ctx).await;
    Ok(Json(pods::assemble(&r, now)))
}

pub async fn monitor_maintenance(
    scope: Option<&[Uuid]>,
) -> Result<Json<MaintenancePage>, StatusCode> {
    let now = Utc::now();
    let Some(ctx) = Ctx::from_env() else {
        return Ok(Json(maintenance::not_configured(now)));
    };
    let owners = load_owners().await?;
    let r = maintenance::read(&ctx).await;
    Ok(Json(maintenance::assemble(
        &r,
        &Scope::new(&owners, scope),
        now,
    )))
}
