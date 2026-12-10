//! The decision surface's ports (`oxy_surface_core::decision_ports`), implemented over the
//! domains that answer them: the workspace runtime for the semantic model, the custom-app
//! domain for access, listings and the build store. The experiments port is
//! `crate::decision_experiments`'s, passed in, so test crates that include this file need
//! not depend on the experiments surface. The one production implementation of
//! each; built here, the composition root, and handed to `oxy-api-decision`'s routes,
//! executor, `ctx.math` door and isolated child as required values.
//!
//! Test crates `#[path]`-include this file (as they include `workspace_ports.rs`), so a
//! decision test reads through the same adapters production does.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use axum::http::HeaderMap;
use axum::response::Response;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_authz::Caller;
use oxy_decision_wire::listing::Listing;
use oxy_surface_core::decision_ports::{
    AppCaller, DecisionApps, DecisionExperiments, DecisionPorts, ViewerStanding, WorkspaceSemantics,
};
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::{DatabaseConnection, DbErr};
use uuid::Uuid;

/// The ports over `runtime`, the host ports the semantic model is opened with, and
/// `queue`, the task queue a run is started on.
pub fn decision_ports(
    runtime: RuntimeHost,
    tenancy: Arc<dyn oxy_shared::domain::tenancy::TenancyMembership>,
    experiments: Arc<dyn DecisionExperiments>,
    queue: Arc<dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>>,
) -> DecisionPorts {
    DecisionPorts {
        semantics: Arc::new(OxyWorkspaceSemantics { runtime }),
        apps: Arc::new(OxyDecisionApps { tenancy }),
        experiments,
        queue,
    }
}

/// [`WorkspaceSemantics`] over the workspace runtime's context.
pub struct OxyWorkspaceSemantics {
    runtime: RuntimeHost,
}

#[async_trait]
impl WorkspaceSemantics for OxyWorkspaceSemantics {
    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, String> {
        use agentic_pipeline::platform::ProjectContext;
        let ctx =
            oxy_workspace_runtime::driver_ctx::build_workspace_ctx(workspace_id, db, &self.runtime)
                .await
                .ok_or("the workspace's semantic model could not be loaded on this node")?;
        ctx.metric_tree_runner_system()
            .ok_or_else(|| "the workspace has no semantic model to read".to_string())
    }
}

/// [`DecisionApps`] over `oxy-custom-apps`, with the tenancy port a viewer's standing
/// reads org membership through.
pub struct OxyDecisionApps {
    tenancy: Arc<dyn oxy_shared::domain::tenancy::TenancyMembership>,
}

fn gate_refusal(e: &oxy_custom_apps::gate::GateError) -> Response {
    let fix = e.pin_not_ready().map(|p| p.fix());
    let not_ready = e.pin_not_ready().zip(fix.as_deref()).map(|(p, fix)| {
        oxy_host_dispatch::gate_response::NotReady {
            environment: &p.environment,
            git_sha: p.git_sha(),
            fix,
            planes_unreadable: p.is_planes_unreadable(),
        }
    });
    oxy_host_dispatch::gate_response::gate_refusal(e.status(), e.message(), e.code(), not_ready)
}

#[async_trait]
impl DecisionApps for OxyDecisionApps {
    async fn gate(&self, headers: &HeaderMap, project_id: Uuid) -> Result<AppCaller, Response> {
        let ctx = oxy_custom_apps::gate::check_custom_app_gates(
            headers,
            project_id,
            // Stated here, not taken from `oxy-api-custom-apps`: this file is
            // also compiled into `oxy-api-decision`'s tests (`#[path]`).
            oxy_custom_apps::gate::GateAuth {
                authz: oxy_access::enforcer(),
                authn: oxy_authn::gate_authn::request_authenticator(
                    oxy_authn::ports::AuthPlatform::new(oxy_platform::ProcessPlatformDb),
                ),
                hosts: oxy_host_dispatch::hosts::current(),
                platform: Arc::new(oxy_platform::ProcessPlatformDb),
                mark_surface: oxy_telemetry::sentry_filter::mark_custom_app_surface,
            },
        )
        .await
        .map_err(|e| gate_refusal(&e))?;
        Ok(AppCaller {
            user: ctx.user.principal().clone(),
            org_id: ctx.org_id,
            db: ctx.db,
        })
    }

    async fn may_publish(&self, db: &DatabaseConnection, caller: &Caller, org_id: Uuid) -> bool {
        oxy_custom_apps::publish_authz::authorize_publish_for(db, caller, org_id)
            .await
            .is_ok()
    }

    async fn may_open(
        &self,
        db: &DatabaseConnection,
        caller: &Caller,
        app: &entity::apps::Model,
    ) -> Result<bool, DbErr> {
        oxy_custom_apps::auth::user_can_access_app(db, caller, app).await
    }

    async fn may_open_non_production(&self, caller: &Caller, app: &entity::apps::Model) -> bool {
        oxy_custom_apps::non_production::may_open_non_production(caller, app).await
    }

    fn is_valid_build_id(&self, id: &str) -> bool {
        oxy_custom_apps::build_store::is_valid_build_id(id)
    }

    async fn put_build(
        &self,
        app_id: Uuid,
        build_id: &str,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<String, String> {
        oxy_custom_apps::build_store::put_build(app_id, build_id, files)
            .await
            .map_err(|e| e.to_string())
    }

    async fn delete_build(&self, app_id: Uuid, build_id: &str) -> Result<(), String> {
        oxy_custom_apps::build_store::delete_build(app_id, build_id)
            .await
            .map_err(|e| e.to_string())
    }

    async fn listings(
        &self,
        db: &DatabaseConnection,
        project_id: Uuid,
        environment: &str,
    ) -> Result<BTreeMap<String, Vec<Listing>>, DbErr> {
        oxy_custom_apps::decision_uses::listings(db, project_id, environment).await
    }

    async fn viewer_standing(
        &self,
        db: &DatabaseConnection,
        org_id: Uuid,
        viewer: &Caller,
        project_id: Uuid,
        app_id: Option<Uuid>,
    ) -> ViewerStanding {
        let reads = oxy_custom_apps::reach::StandingReads {
            db,
            tenancy: self.tenancy.as_ref(),
        };
        let s = oxy_custom_apps::reach::viewer_standing(reads, org_id, viewer, project_id, app_id)
            .await;
        ViewerStanding {
            app_admin: s.app_admin,
            member: s.member,
        }
    }
}
