//! `oxy-api-experiment`'s port
//! ([`oxy_api_experiment::ports::ExperimentWorkspaces`]) over the workspace
//! runtime: the promoted revision's compiled scan, and `build_workspace_ctx`'s
//! system-mode metric-tree runner.
//!
//! The experiment tests build their executors over it through
//! `oxy_server::surface_contexts::experiment`, as `oxy-server` wires it.

use std::sync::Arc;

use agentic_runtime::platform::ProjectContext;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_api_experiment::ports::{
    CompiledWorkspace, ExperimentWorkspaces, NoSystemRunner, OpenRefusal,
};
use oxy_config::workspace_source::WorkspaceIdentity;
use oxy_config_loader::adapters::workspace::background::build_workspace_manager;
use oxy_workspace_request::MetricScan;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`ExperimentWorkspaces`] over the workspace runtime.
pub struct ExperimentWorkspacesAdapter {
    host: RuntimeHost,
}

impl ExperimentWorkspacesAdapter {
    /// The port over the runtime host the experiment jobs open their
    /// workspaces with.
    pub fn port(host: RuntimeHost) -> Arc<dyn ExperimentWorkspaces> {
        Arc::new(Self { host })
    }
}

#[async_trait::async_trait]
impl ExperimentWorkspaces for ExperimentWorkspacesAdapter {
    async fn open_compiled(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
        revision: Uuid,
    ) -> Result<CompiledWorkspace, OpenRefusal> {
        let manager = build_workspace_manager(db, workspace_id, self.host.revisions())
            .await
            .map_err(OpenRefusal::Building)?;
        // Checked before the scan is resolved: a miss asks for a compile,
        // which a stale revision must not.
        let actual = manager.revision_id();
        if actual != Some(revision) {
            return Err(OpenRefusal::Revision { actual });
        }
        let resolved = oxy_workspace_runtime::scan_source::resolve_compiled_scan_source(
            &manager,
            self.host.compile(),
        )
        .await
        .map_err(|e| OpenRefusal::Scan(e.message()))?;
        let scan = MetricScan {
            source_revision: resolved.source_revision(&manager),
            databases: oxy_workspace_runtime::metric_tree_exec::workspace_databases(&manager),
            scan: resolved.scan,
        };
        Ok(CompiledWorkspace {
            source: Arc::new(manager.into_read_only()),
            scan,
        })
    }

    async fn system_runner(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<Arc<dyn MetricTreeRunner>, NoSystemRunner> {
        let ctx =
            oxy_workspace_runtime::driver_ctx::build_workspace_ctx(workspace_id, db, &self.host)
                .await
                .ok_or(NoSystemRunner::NoContext)?;
        ctx.metric_tree_runner_system()
            .ok_or(NoSystemRunner::NoRunner)
    }
}
