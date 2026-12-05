//! The world model's customer-app twins: what a custom-app bundle reads
//! through the SDK (`useWorldModel`, `useWorldModelInstances`,
//! `useMeasureBreakdown`, peer cohorts) at
//! `/api/projects/{project_id}/semantic/{world-model*,cohort}`.
//!
//! The IDE serves the same model on the workspace tree (`crate::graph`,
//! `crate::cohort`), and both answer from `oxy_world_model::{graph, cohort}`.
//! What differs is how a caller gets in and what it may see. A bundle passes
//! the customer-app gate, inline (session cookie or API key), so these routes
//! ride `SurfaceSeams::public` outside the auth stack, as they did in
//! `oxy-app`'s public tree. Every read is scoped to the viewer's reach. The
//! gate, the project context, the compile-boundary scan, the project-scoped
//! result cache are the data plane's (the workspace runtime's
//! `semantic_boundary`, shared with the metric-tree twins in
//! `oxy-api-custom-apps`), reached through this crate's
//! [`crate::ports::CustomAppBoundaries`] (domain S3-3); the error envelope is
//! `oxy_workspace_request::custom_app_http`. The gate itself runs here, in
//! [`enter_semantic_boundary`], since the boundary takes only its answer
//! (depth stage C, A2).

use axum::Json;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Response};
use oxy_custom_apps::gate::CustomAppContext;
use oxy_surface_core::operating_graph::reach::Reach;
use serde::Serialize;

use crate::ports::{CustomAppBoundaries, CustomAppBoundary};
use uuid::Uuid;

pub mod cohort;
pub mod world_model;

/// The response for a refusal or failure the gate's decision half reports:
/// the same `oxy_host_dispatch::gate_response::gate_refusal` envelope
/// `oxy-api-custom-apps` answers with (`a_gate_error_becomes_the_response_it_always_was`
/// pins both).
fn gate_error_response(e: &oxy_custom_apps::gate::GateError) -> Response {
    e.render(oxy_host_dispatch::gate_response::gate_refusal)
}

/// What the custom-app gate authenticates through (domain CA5): the server's
/// enforcer and oxy-authn's authenticator over this process's platform. Each
/// surface states it, because a surface may not import a sibling.
fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
    oxy_custom_apps::gate::GateAuth {
        authz: oxy_server_authz::enforcer(),
        authn: oxy_authn::gate_authn::request_authenticator(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        hosts: oxy_host_dispatch::hosts::current(),
        platform: std::sync::Arc::new(oxy_platform::ProcessPlatformDb),
        mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
    }
}

/// Run the customer-app gate chain, then the workspace runtime's semantic
/// boundary (the project context and the scan) at the gate's caller and pin.
/// The gate runs first, so a request that fails it never reaches the boundary
/// or its body parse. Returns the gate's own context beside the boundary: the
/// twins read the viewer, the connection and the org from it.
///
/// `oxy-api-custom-apps` runs the same chain for the metric-tree twins
/// (`custom_apps_gates::enter_semantic_boundary`); a surface may not import
/// another, so each states the two steps, and both answer a refusal with
/// `oxy_host_dispatch::gate_response::gate_refusal`.
///
/// `boundaries` is the port the surface state carries
/// ([`crate::WorldModelState::boundaries`]).
pub async fn enter_semantic_boundary(
    headers: &HeaderMap,
    project_id: Uuid,
    boundaries: &dyn CustomAppBoundaries,
) -> Result<(CustomAppContext, Box<dyn CustomAppBoundary>), Response> {
    // 1. Shared gates (auth → origin → workspace → org membership).
    let app = oxy_custom_apps::gate::check_custom_app_gates(headers, project_id, gate_auth())
        .await
        .map_err(|e| gate_error_response(&e))?;
    // 2. The project context and the scan, at the gate's caller and pin.
    //    `gated()` is the one place the gate's answer is built (it carries the
    //    staging pin that picks the result-cache partition).
    let boundary = boundaries.open(app.gated()).await?;
    Ok((app, boundary))
}

/// Serialize `value`, store it in `boundary`'s result cache under `(ns, key)`,
/// and respond with the JSON body. Only successful responses reach here —
/// errors are never cached.
pub(crate) fn cache_store<T: Serialize>(
    boundary: &dyn CustomAppBoundary,
    ns: &'static str,
    key: &str,
    value: &T,
) -> Response {
    match serde_json::to_vec(value) {
        Ok(bytes) => boundary.cache_store(ns, key, bytes),
        Err(e) => {
            tracing::error!("semantic-analysis serialize failed: {e}");
            Json(value).into_response()
        }
    }
}

/// `ctx.user.reach` for the gate's viewer: the caller of `ctx.user`, WITH the
/// credential the request arrived with, as the domain built it before it took
/// a caller (`Caller::from_user`). Org membership is asked through `tenancy`,
/// the kernel's membership port the surface state carries
/// ([`crate::WorldModelState::tenancy`]).
pub async fn viewer_reach(
    ctx: &CustomAppContext,
    tenancy: &dyn oxy_shared::domain::tenancy::TenancyMembership,
    project_id: Uuid,
    app_id: Option<Uuid>,
) -> Reach {
    let viewer = oxy_server_authz::Caller::from_user(&ctx.user);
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
/// operating-graph tests pin it against `oxy_api_custom_apps::custom_apps_gates::reach_of_viewer`.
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
#[path = "gate_tests.rs"]
mod tests;
