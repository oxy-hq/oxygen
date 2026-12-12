//! The data-plane gate chain, answered as a response: `oxy_custom_apps::gate`
//! holds the steps and the refusals; this maps a refusal onto the JSON envelope
//! the SDK reads (`oxy_host_dispatch::gate_response`).
//!
//! **A twin, on purpose.** `oxy-api-custom-apps` states the same chain in its
//! `custom_apps_gates` for the routes it kept, and `oxy-server` for
//! `oxy-api-world-model` (its `CustomAppBoundaries` adapter,
//! `surface_contexts::world_model`): a surface may not depend on a sibling surface (domain CA3,
//! 2026-12-02, which cut this crate out of `oxy-api-custom-apps`), and every
//! step lives below all three (`oxy_custom_apps::gate`, `oxy_access`, the
//! workspace runtime), so each states only the composition. Three things keep
//! the copies one rule: the gate's refusals render through the same
//! `gate_refusal` (`a_gate_error_becomes_the_response_it_always_was`, here
//! and in both siblings), `reach_of_viewer` is pinned against both siblings'
//! (`operating_graph_surfaces::both_surfaces_compose_the_same_reach` in
//! `oxy-server`), and the workspace runtime is reached through the one port
//! `oxy-server` builds at the mount (`CustomAppsAgentState::workspaces`; the
//! runtime host itself until domain S3-7 CA-d3).
//!
//! It is also where a gated request meets that port. The port takes the
//! gate's answer as plain fields (`GatedCaller`), which the gate's context
//! builds in one place (`CustomAppContext::gated`); a handler hands it to
//! `AgentWorkspaces::context`, and [`enter_semantic_boundary`] runs the gate
//! and then the port's semantic boundary.
//!
//! Auth still runs BEFORE body parse: every handler takes its body as raw
//! bytes and parses it only after the gate passes, so an unauthenticated 422
//! cannot leak that a route exists or what it expects. The result caches the
//! query routes read sit below this gate too (`oxy-customer-apps-perf`).

use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use oxy_custom_apps::gate::GateError;
use oxy_surface_core::operating_graph::reach::Reach;
use uuid::Uuid;

use crate::ports::{AgentBoundary, AgentWorkspaces};

pub use oxy_custom_apps::gate::{CustomAppContext, frontline_worker_with_app_grant};

/// The response for a refusal or failure the decision half reports.
fn gate_error_response(e: &GateError) -> Response {
    e.render(oxy_host_dispatch::gate_response::gate_refusal)
}

/// What the custom-app gate authenticates through (domain CA5): the server's
/// enforcer and oxy-authn's authenticator over this process's platform. Each
/// surface states it, because a surface may not import a sibling.
fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
    oxy_custom_apps::gate::GateAuth {
        authz: oxy_access::enforcer(),
        authn: oxy_authn::gate_authn::request_authenticator(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        hosts: oxy_host_dispatch::hosts::current(),
        platform: std::sync::Arc::new(oxy_platform::ProcessPlatformDb),
        mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
    }
}

/// `oxy_custom_apps::gate::check_custom_app_gates`, with a refusal turned
/// into its response. Returns the resolved context on success; handlers
/// pattern-match the `Err` arm and early-return.
pub async fn check_custom_app_gates(
    headers: &HeaderMap,
    project_id: Uuid,
) -> Result<CustomAppContext, Response> {
    oxy_custom_apps::gate::check_custom_app_gates(headers, project_id, gate_auth())
        .await
        .map_err(|e| gate_error_response(&e))
}

/// [`check_custom_app_gates`] for the reads that also admit the platform
/// checker on an app's staging and its production (`/query`,
/// `/semantic-query`, `/boot`, `shell-context`):
/// `oxy_custom_apps::gate::check_custom_app_read_gates`.
pub async fn check_custom_app_read_gates(
    headers: &HeaderMap,
    project_id: Uuid,
) -> Result<CustomAppContext, Response> {
    oxy_custom_apps::gate::check_custom_app_read_gates(headers, project_id, gate_auth())
        .await
        .map_err(|e| gate_error_response(&e))
}

/// Run the customer-app gate chain, then the workspace runtime's semantic
/// boundary (through [`crate::ports::AgentWorkspaces::open_boundary`]: the
/// project context and the scan) — the prelude the metric-tree twins enter
/// by. The gate runs first, so a request that fails it never reaches the
/// boundary or its body parse.
pub async fn enter_semantic_boundary(
    headers: &HeaderMap,
    project_id: Uuid,
    workspaces: &dyn AgentWorkspaces,
) -> Result<Box<dyn AgentBoundary>, Response> {
    // 1. Shared gates (auth → origin → workspace → org membership).
    let app = check_custom_app_gates(headers, project_id).await?;
    // 2. The project context and the scan, at the gate's caller and pin.
    workspaces.open_boundary(app.gated()).await
}

/// Serialize `value`, store it under `(ns, key)` in the boundary's partition
/// and answer with it; a value that cannot be serialized is answered
/// uncached, as the runtime's `cache_store` did.
pub fn cache_store<T: serde::Serialize>(
    boundary: &dyn AgentBoundary,
    ns: &'static str,
    key: &str,
    value: &T,
) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => boundary.cache_store(ns, key, bytes),
        Err(e) => {
            tracing::error!("semantic-analysis serialize failed: {e}");
            axum::Json(value).into_response()
        }
    }
}

/// `ctx.user.reach` for the gate's viewer: the caller of `ctx.user`, WITH the
/// credential the request arrived with, as the domain built it before it took
/// a caller (`Caller::from_user`). Org membership is asked through `tenancy`,
/// the kernel's membership port the surface state carries
/// ([`crate::CustomAppsAgentState::tenancy`]).
pub async fn viewer_reach(
    ctx: &CustomAppContext,
    tenancy: &dyn oxy_shared::domain::tenancy::TenancyMembership,
    project_id: Uuid,
    app_id: Option<Uuid>,
) -> Reach {
    let viewer = oxy_access::Caller::from_user(&ctx.user);
    reach_of_viewer(
        oxy_custom_apps::reach::StandingReads {
            db: &ctx.db,
            tenancy,
        },
        ctx.org_id,
        viewer.as_contract(),
        project_id,
        app_id,
    )
    .await
}

/// The viewer's standing (`oxy_custom_apps::reach::viewer_standing`) and
/// positions (`held_by`), read together, then the rule (`reach_of`). It only
/// composes the two: a failed positions read is nowhere, as it always was. The
/// operating-graph tests pin it against `oxy_server::custom_apps_launcher_door::gates::reach_of_viewer`
/// and `oxy_server::surface_contexts::world_model::reach_of_viewer`.
pub async fn reach_of_viewer(
    reads: oxy_custom_apps::reach::StandingReads<'_>,
    org_id: Uuid,
    viewer: &oxy_authz::Caller,
    project_id: Uuid,
    app_id: Option<Uuid>,
) -> Reach {
    use oxy_surface_core::operating_graph::reach::{Caller, held_by, reach_of};
    let (standing, held) = tokio::join!(
        oxy_custom_apps::reach::viewer_standing(reads, org_id, viewer, project_id, app_id),
        held_by(reads.db, org_id, viewer.user_id),
    );
    match held {
        Ok(held) => reach_of(
            Caller {
                system: false,
                app_admin: standing.app_admin,
                member: standing.member,
            },
            &held,
        ),
        Err(e) => {
            tracing::error!("reach lookup failed: {e}");
            Reach::nowhere()
        }
    }
}

#[cfg(test)]
#[path = "custom_apps_gates_tests.rs"]
mod tests;
