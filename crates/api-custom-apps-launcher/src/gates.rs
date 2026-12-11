//! The data-plane gate chain, answered as a response: `oxy_custom_apps::gate`
//! holds the steps and the refusals; this maps a refusal onto the JSON envelope
//! the SDK reads (`oxy_host_dispatch::gate_response`).
//!
//! The runtime takes the gate's answer as plain fields (`GatedCaller`), so it
//! does not depend on `oxy-custom-apps`; the gate's context builds them in one
//! place (`CustomAppContext::gated`). The project context and the semantic
//! boundary over them are `oxy-api-custom-apps-agent`'s `custom_apps_gates`
//! (`CustomAppContextExt`, `enter_semantic_boundary`, over `RuntimePorts`)
//! since domain CA3; the `AppState` copies that stayed here, dead in `src`,
//! were deleted in domain S1-6c. Up from `oxy-workspace-runtime`'s
//! `custom_apps_gates` in depth stage C (A2, 2026-11-27); `gates` since
//! custom-apps split C11a moved it from the console into the launcher, beside
//! the agent piece's twin of the old name.
//!
//! Auth still runs BEFORE body parse: every handler takes its body as raw
//! bytes and parses it only after the gate passes, so an unauthenticated 422
//! cannot leak that a route exists or what it expects.

use axum::http::HeaderMap;
use axum::response::Response;
use oxy_custom_apps::gate::GateError;
use oxy_surface_core::operating_graph::reach::Reach;
use uuid::Uuid;

use oxy_custom_apps::gate::CustomAppContext;

/// The response for a refusal or failure the decision half reports.
fn gate_error_response(e: &GateError) -> Response {
    e.render(oxy_host_dispatch::gate_response::gate_refusal)
}

/// `oxy_custom_apps::gate::check_custom_app_gates`, with a refusal turned
/// into its response. Returns the resolved context on success; handlers
/// pattern-match the `Err` arm and early-return.
pub async fn check_custom_app_gates(
    headers: &HeaderMap,
    project_id: Uuid,
) -> Result<CustomAppContext, Response> {
    oxy_custom_apps::gate::check_custom_app_gates(headers, project_id, crate::gate_auth())
        .await
        .map_err(|e| gate_error_response(&e))
}

/// [`check_custom_app_gates`] for the reads that also admit the platform
/// checker on an app's staging and its production (`/query`,
/// `/semantic-query`, `shell-context`):
/// `oxy_custom_apps::gate::check_custom_app_read_gates`.
pub async fn check_custom_app_read_gates(
    headers: &HeaderMap,
    project_id: Uuid,
) -> Result<CustomAppContext, Response> {
    oxy_custom_apps::gate::check_custom_app_read_gates(headers, project_id, crate::gate_auth())
        .await
        .map_err(|e| gate_error_response(&e))
}

/// `ctx.user.reach` for the gate's viewer: the caller of `ctx.user`, WITH the
/// credential the request arrived with, as the domain built it before it took
/// a caller (`Caller::from_user`). Org membership is asked through `tenancy`,
/// the kernel's membership port router state carries (`AppState::tenancy`).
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
/// operating-graph tests pin it against `oxy_server::surface_contexts::world_model::reach_of_viewer`.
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
#[path = "gates_tests.rs"]
mod tests;
