//! A real `ProjectFunctionHost` over a workspace, built where the caller says —
//! inside a staging pin or not, over a manager at a given revision or the
//! working copy. Only `ctx.airway.run` is exercised.

use std::path::Path;
use std::sync::Arc;

use agentic_connector::DatabaseConnector;
use oxy_config::workspace_origin::OnMissing;
use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
use oxy_custom_apps_runtime::env_policy::EnvPolicy;
use oxy_server::custom_apps_functions_door::custom_apps_functions::InvocationIdentity;
use oxy_server::custom_apps_functions_door::custom_apps_functions::host::{
    FunctionCapabilities, ProjectFunctionHost, into_arc,
};
use oxy_server::custom_apps_functions_door::custom_apps_functions::runtime::FunctionHost;
use oxy_server::custom_apps_functions_door::custom_apps_functions::seam::{
    FunctionProjectContext, FunctionQueryExecutor,
};
use oxy_server::surface_contexts::custom_apps::OxyFunctionContext;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

struct NoQueries;

#[async_trait::async_trait]
impl FunctionQueryExecutor for NoQueries {
    async fn execute(
        &self,
        _connector: Arc<dyn DatabaseConnector>,
        _sql: &str,
        _max_rows: usize,
    ) -> Result<Vec<serde_json::Value>, String> {
        Err("not exercised".into())
    }

    /// No caller's role: this executor builds no context a role would mint for.
    async fn resolve_caller_role(
        &self,
        _db: &sea_orm::DatabaseConnection,
        _workspace_id: uuid::Uuid,
        _org_id: uuid::Uuid,
        _caller: &oxy_authz::Caller,
    ) -> Option<(oxy_authz::WorkspaceRole, bool)> {
        None
    }

    fn relation_invalidator(&self) -> Arc<dyn oxy_shared::read_plane::RelationInvalidator> {
        Arc::new(oxy_surface_core::function_seam::NoInvalidation)
    }
}

/// The runtime host the function's project context is built with: no
/// compiles, no monitoring, and the real workspace and feature-flags ports.
fn runtime_host() -> oxy_workspace_runtime::runtime_host::RuntimeHost {
    oxy_workspace_runtime::runtime_host::RuntimeHost::new(
        oxy_workspace_runtime::runtime_host::RuntimeHostParts {
            compile: oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
            )),
            dispatcher: crate::no_compiles::factory(),
            monitoring: crate::no_monitoring::adapters(),
            revisions: oxy_compile_runtime::compiled_revisions(),
            pool_ceiling: oxy_surface_core::config::BootConfig::current()
                .airhouse_pool
                .ceiling(),
            workspace_opener: crate::workspace_ports::workspace_opener(),
            local_duckdb: crate::workspace_ports::local_duckdb(),
            feature_flags: crate::workspace_ports::feature_flags(),
            metric_usage: crate::workspace_ports::metric_usage(),
        },
    )
}

/// A host for `workspace`, its manager built at `revision` (`None`: the
/// working copy at `root`).
pub(super) async fn host(
    db: &DatabaseConnection,
    workspace: Uuid,
    root: &Path,
    revision: Option<Uuid>,
) -> Arc<dyn FunctionHost> {
    let manager = WorkspaceBuilder::new(workspace)
        .with_working_copy(root, revision, OnMissing::Fail)
        .await
        .expect("config loads")
        .build()
        .await
        .expect("workspace manager");
    let project = Arc::new(OxyProjectContext::new(manager, &runtime_host()));
    into_arc(ProjectFunctionHost::new(
        Arc::new(OxyFunctionContext(
            project,
            // Production's airway port over `db`, as `oxy-server` builds it
            // (depth agentic-4 B4b): the seed goes through it.
            agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
                agentic_pipeline::drivers::PipelineDeps {
                    db: db.clone(),
                    runtime: Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
                    router: agentic_core::task_router::noop_router(),
                },
            )
            .airway,
        )) as Arc<dyn FunctionProjectContext>,
        Arc::new(NoQueries),
        (db.clone(), crate::host_ports()),
        vec![],
        workspace,
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::nil(),
        "Staging".into(),
        FunctionCapabilities::default(),
        Default::default(),
        oxy_surface_core::operating_graph::reach::Reach::nowhere(),
        InvocationIdentity {
            invocation_id: Uuid::new_v4(),
            function_name: "kick-off-elt".into(),
            mode: "route".into(),
            request_id: None,
            app_slug: "staging".into(),
            user_id: None,
            user_email: None,
            credential_token_id: None,
        },
        // Admitted to production: what makes a branch read here S9's case,
        // decided by `EnvPolicy::decide_on_branch`.
        EnvPolicy::production(),
    ))
}
