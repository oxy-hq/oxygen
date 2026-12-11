//! `oxy-api-world-model`'s port
//! ([`oxy_api_world_model::ports::CustomAppBoundaries`]): the custom-app gate
//! and the viewer's reach, which are the custom-apps domain's, and the
//! workspace runtime's `semantic_boundary` behind them (the gated caller's
//! project context and scan, the layer load, and the project-scoped result
//! cache the metric-tree twins in `oxy-api-custom-apps` share).
//!
//! The translation (ACL) between world-model and custom-apps lives here, so
//! the world-model surface names nothing of `oxy-custom-apps`: the gate's
//! answer (`CustomAppContext`) becomes the surface's `GatedViewer`, and a gate
//! refusal becomes the `gate_refusal` envelope. The caller the boundary opens
//! for is the gate's answer (`app.gated()`): a `GatedCaller` has one
//! constructor, the gate's.
//!
//! Standalone (it names no sibling module), because the world-model tests
//! `#[path]`-include it to build a surface state over the real port.

use std::sync::Arc;

use axum::http::HeaderMap;
use axum::response::Response;
use oxy_api_world_model::ports::{CustomAppBoundaries, CustomAppBoundary, GatedViewer};
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkingCopySource;
use oxy_shared::domain::tenancy::TenancyMembership;
use oxy_surface_core::operating_graph::reach::Reach;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use oxy_workspace_runtime::semantic_boundary::{self, SemanticBoundary, open_semantic_boundary};
use uuid::Uuid;

/// [`CustomAppBoundaries`] over the custom-app gate and `semantic_boundary`.
pub struct CustomAppBoundariesAdapter {
    host: RuntimeHost,
    /// The kernel's org-membership port the viewer's standing is asked
    /// through (`AppState::tenancy`).
    tenancy: Arc<dyn TenancyMembership>,
}

impl CustomAppBoundariesAdapter {
    /// The port over the runtime host the boundary's context is built with,
    /// and the membership port the viewer's reach reads.
    pub fn port(
        host: RuntimeHost,
        tenancy: Arc<dyn TenancyMembership>,
    ) -> Arc<dyn CustomAppBoundaries> {
        Arc::new(Self { host, tenancy })
    }
}

/// The response for a refusal or failure the gate's decision half reports:
/// the same `oxy_host_dispatch::gate_response::gate_refusal` envelope
/// `oxy-api-custom-apps` answers with (`a_gate_error_becomes_the_response_it_always_was`
/// pins both).
pub(crate) fn gate_error_response(e: &oxy_custom_apps::gate::GateError) -> Response {
    e.render(oxy_host_dispatch::gate_response::gate_refusal)
}

/// What the custom-app gate authenticates through (domain CA5): the server's
/// enforcer and oxy-authn's authenticator over this process's platform.
fn gate_auth() -> oxy_custom_apps::gate::GateAuth {
    oxy_custom_apps::gate::GateAuth {
        authz: oxy_access::enforcer(),
        authn: oxy_authn::gate_authn::request_authenticator(oxy_authn::ports::AuthPlatform::new(
            oxy_platform::ProcessPlatformDb,
        )),
        hosts: oxy_host_dispatch::hosts::current(),
        platform: Arc::new(oxy_platform::ProcessPlatformDb),
        mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
    }
}

/// The viewer's standing (`oxy_custom_apps::reach::viewer_standing`) and
/// positions (`held_by`), read together, then the rule (`reach_of`). It only
/// composes the two: a failed positions read is nowhere, as it always was. The
/// operating-graph tests pin it against
/// `oxy_server::custom_apps_launcher_door::gates::reach_of_viewer`.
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

/// One opened boundary.
struct Opened(SemanticBoundary);

impl CustomAppBoundary for Opened {
    fn source(&self) -> Arc<dyn WorkingCopySource> {
        self.0.proj_ctx.workspace_source()
    }

    fn scan(&self) -> ScanDir {
        self.0.scan.clone()
    }

    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response> {
        semantic_boundary::cache_lookup(&self.0, ns, key, refresh)
    }

    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response {
        semantic_boundary::cache_store_bytes(&self.0, ns, key, body)
    }
}

#[async_trait::async_trait]
impl CustomAppBoundaries for CustomAppBoundariesAdapter {
    async fn enter(
        &self,
        headers: &HeaderMap,
        project_id: Uuid,
    ) -> Result<(GatedViewer, Box<dyn CustomAppBoundary>), Response> {
        // 1. Shared gates (auth → origin → workspace → org membership).
        let app = oxy_custom_apps::gate::check_custom_app_gates(headers, project_id, gate_auth())
            .await
            .map_err(|e| gate_error_response(&e))?;
        // 2. The project context and the scan, at the gate's caller and pin.
        //    `gated()` is the one place the gate's answer is built (it carries
        //    the staging pin that picks the result-cache partition).
        let boundary = open_semantic_boundary(app.gated(), &self.host).await?;
        let viewer = GatedViewer {
            caller: oxy_access::Caller::from_user(&app.user).into(),
            user_id: app.user.id,
            org_id: app.org_id,
            db: app.db,
        };
        Ok((viewer, Box::new(Opened(boundary))))
    }

    async fn viewer_reach(
        &self,
        viewer: &GatedViewer,
        project_id: Uuid,
        app_id: Option<Uuid>,
    ) -> Reach {
        reach_of_viewer(
            oxy_custom_apps::reach::StandingReads {
                db: &viewer.db,
                tenancy: self.tenancy.as_ref(),
            },
            viewer.org_id,
            &viewer.caller,
            project_id,
            app_id,
        )
        .await
    }

    async fn load_layer(
        &self,
        scan: ScanDir,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, Response> {
        semantic_boundary::load_layer(scan).await
    }
}

#[cfg(test)]
#[path = "world_model_gate_tests.rs"]
mod gate_tests;
