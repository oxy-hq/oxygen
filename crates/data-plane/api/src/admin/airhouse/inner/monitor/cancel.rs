//! `POST /admin/airhouse/activity/{query_id}/cancel`: cancel one running
//! statement, on the pod that runs it.
//!
//! The only write on the Activity page. Three things make it safe to expose:
//!
//! - **The pod is named by the row, and checked.** Each running row carries its
//!   pod's address; the request echoes it. The address is only used when it is
//!   one the configured pools resolve to right now, so the route cannot be
//!   pointed at any other host.
//! - **The tenant is named too**, and the pod refuses an id that belongs to
//!   another tenant, so a stale or forged id cannot cancel someone else's work.
//! - **Every engine answer maps to one status** ([`answer_for`]): a refusal is
//!   told apart, never folded into a 500.
//!
//! The caller's reach over the tenant's org is the shim's fence
//! ([`crate::admin::airhouse`]); this file does the work.

use std::net::SocketAddr;

use ::airhouse::stats::StatsEndpoint;
use ::airhouse::stats::StatsError;
use ::airhouse::stats::data_planes::pod_addresses;
use ::airhouse::stats::v1::{CancelRefusal, refusal};
use axum::http::StatusCode;
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::common::Ctx;

/// A statement id is a short token; this bounds what is put in a URL.
const MAX_ID_LEN: usize = 128;

/// What the Activity row sends back.
#[derive(Debug, Clone, Deserialize)]
pub struct CancelRequest {
    pub tenant: String,
    /// The pod's `ip:port`, as the running row carries it.
    pub pod: String,
}

/// What a cancel answers: the pod delivered the signal. A statement that
/// finished first completes normally, which the page says.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Cancelled {
    pub query_id: String,
    pub tenant: String,
    pub pod: String,
    /// The statement's state when the signal was delivered.
    pub state: String,
}

pub type CancelError = (StatusCode, String);

/// A request that is well formed: the id and tenant fit a URL, the pod is an address.
pub(super) fn check(query_id: &str, req: &CancelRequest) -> Result<SocketAddr, CancelError> {
    let bad = |what: &str| (StatusCode::BAD_REQUEST, format!("{what} is not valid"));
    if query_id.is_empty() || query_id.len() > MAX_ID_LEN {
        return Err(bad("the statement id"));
    }
    if req.tenant.is_empty() || req.tenant.len() > MAX_ID_LEN {
        return Err(bad("the tenant"));
    }
    req.pod.parse().map_err(|_| bad("the pod address"))
}

/// The one status and message each engine answer becomes. Total: a refusal
/// never falls through to a 500.
///
/// - 404: the statement is gone from the pod.
/// - 409: cancel is off on this Airhouse (no token), a setting to change.
/// - 501: this Airhouse is too old to cancel.
/// - 502: everything else the pod did or did not do: it is upstream's failure.
pub(super) fn answer_for(err: &StatsError) -> CancelError {
    match refusal(err) {
        CancelRefusal::NotRunning => (
            StatusCode::NOT_FOUND,
            "That statement is no longer running on this pod.".into(),
        ),
        CancelRefusal::CancelOff => (
            StatusCode::CONFLICT,
            "This Airhouse has no monitoring token configured, so cancel is off. \
             Set AIRHOUSE_MONITORING_TOKEN to the same value on its data-plane pods and on Oxy."
                .into(),
        ),
        CancelRefusal::NoRoute => (
            StatusCode::NOT_IMPLEMENTED,
            "This Airhouse version cannot cancel statements.".into(),
        ),
        CancelRefusal::TokenRejected => (
            StatusCode::BAD_GATEWAY,
            "Airhouse rejected Oxy's monitoring token. AIRHOUSE_MONITORING_TOKEN must be \
             the same value on Oxy and on the pod."
                .into(),
        ),
        CancelRefusal::ControlPod => (
            StatusCode::BAD_GATEWAY,
            "That pod is a control-plane pod and runs no statements.".into(),
        ),
        CancelRefusal::Unreachable | CancelRefusal::Other => (
            StatusCode::BAD_GATEWAY,
            format!("Could not cancel on the pod: {err}"),
        ),
    }
}

/// Ask `pod` to cancel. The pod and the answer mapping, with no database.
pub(super) async fn cancel_on(
    pod: &StatsEndpoint,
    pod_label: &str,
    query_id: &str,
    tenant: &str,
) -> Result<Cancelled, CancelError> {
    let done = pod
        .v1_cancel_statement(query_id, tenant)
        .await
        .map_err(|e| answer_for(&e))?;
    // The pod's own word on delivery. A 200 that says otherwise is not a cancel.
    if !done.body.cancelled {
        return Err((
            StatusCode::BAD_GATEWAY,
            "The pod answered, but did not deliver the cancel.".into(),
        ));
    }
    Ok(Cancelled {
        query_id: query_id.to_string(),
        tenant: tenant.to_string(),
        pod: pod_label.to_string(),
        state: done.body.state,
    })
}

/// Whether `pod` is one of the addresses the pools resolve to.
pub(super) async fn is_current_pod(ctx: &Ctx, pod: SocketAddr) -> bool {
    for pool in &ctx.pools {
        if let Ok(addrs) = pod_addresses(pool).await
            && addrs.contains(&pod)
        {
            return true;
        }
    }
    false
}

/// The workspace and org a tenant belongs to, for the shim's fence and audit.
/// `None` is a tenant Oxy has no row for.
#[derive(Debug, Clone, Copy)]
pub struct TenantOwner {
    pub workspace_id: Uuid,
    pub org_id: Option<Uuid>,
}

pub async fn tenant_owner(tenant: &str) -> Result<Option<TenantOwner>, CancelError> {
    use ::airhouse::entity::tenants::{Column, Entity};
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(internal)?;
    let Some(row) = Entity::find()
        .filter(Column::AirhouseTenantId.eq(tenant))
        .one(&db)
        .await
        .map_err(internal)?
    else {
        return Ok(None);
    };
    let org_id = entity::prelude::Workspaces::find_by_id(row.workspace_id)
        .one(&db)
        .await
        .map_err(internal)?
        .and_then(|w| w.org_id);
    Ok(Some(TenantOwner {
        workspace_id: row.workspace_id,
        org_id,
    }))
}

fn internal(e: impl std::fmt::Display) -> CancelError {
    tracing::error!("airhouse cancel: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
}

/// Cancel `query_id` on the pod the request names. The caller has already been
/// fenced to the tenant's org.
pub async fn cancel_statement(
    query_id: &str,
    req: &CancelRequest,
) -> Result<Cancelled, CancelError> {
    let pod = check(query_id, req)?;
    let Some(ctx) = Ctx::from_env() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Airhouse is not configured on this deployment".into(),
        ));
    };
    cancel_in(&ctx, pod, query_id, &req.tenant).await
}

/// [`cancel_statement`] once the pools are known: only a pod they resolve to is
/// ever called, so the route cannot be aimed at another host.
async fn cancel_in(
    ctx: &Ctx,
    pod: SocketAddr,
    query_id: &str,
    tenant: &str,
) -> Result<Cancelled, CancelError> {
    if !is_current_pod(ctx, pod).await {
        return Err((
            StatusCode::NOT_FOUND,
            "That pod is not in the data-plane pool any more. Refresh the page.".into(),
        ));
    }
    let endpoint = StatsEndpoint::new(format!("http://{pod}"));
    cancel_on(&endpoint, &pod.to_string(), query_id, tenant).await
}

#[cfg(test)]
mod tests;
