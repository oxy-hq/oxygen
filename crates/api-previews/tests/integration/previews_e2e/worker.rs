//! A worker in the background, as a deployment has one: every tick it drives
//! the workspace's pending global runs the way the latency worker does — the
//! compile a preview queued, the change check that compile queued, a staff dry
//! run — with the production `PreviewRunResolver` and the change check's
//! executor registered as production registers it, then runs the previews
//! maintenance sweep that advances each workspace's queue.

use std::sync::Arc;
use std::time::Duration;

use agentic_core::task_executor::CustomTaskRegistry;
use agentic_pipeline::platform::PlatformContext;
use agentic_runtime::state::RuntimeState;
use oxy_api_previews::analyze::PreviewAnalyzeExecutor;
use oxy_api_previews::preview_runtime::PreviewRunResolver;
use oxy_config_loader::adapters::workspace::builder::WorkspaceBuilder;
use oxy_previews::queue::analyze::PREVIEW_ANALYZE_KIND;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use tokio::task::JoinHandle;

use super::fixture::Fx;

/// Stops the loop when dropped.
pub(super) struct Worker(JoinHandle<()>);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// The workspace's production context at its promoted revision, with the
/// database a compile dispatch needs.
async fn base_ctx(fx: &Fx, root: &std::path::Path) -> Arc<dyn PlatformContext> {
    std::fs::write(root.join("config.yml"), "databases: []\nmodels: []\n").unwrap();
    let manager = WorkspaceBuilder::new(fx.ws)
        .with_working_copy(
            root,
            Some(fx.main_revision),
            oxy_config::workspace_origin::OnMissing::Empty,
        )
        .await
        .expect("base config")
        .build()
        .await
        .expect("base manager");
    Arc::new(
        OxyProjectContext::new(manager, &crate::runtime_host()).with_db(Arc::new(fx.db.clone())),
    )
}

pub(super) async fn start(fx: &Fx) -> Worker {
    let root = tempfile::tempdir().unwrap();
    let base = base_ctx(fx, root.path()).await;
    let db = fx.db.clone();
    let ws = fx.ws;
    let resolver = PreviewRunResolver::shared(
        &db,
        oxy_api_previews::airhouse_ports::WorkspaceAirhouse::shared(crate::contexts()),
        crate::contexts(),
        agentic_runtime::state::RunObservers::none(),
        std::sync::Arc::new(agentic_runtime::orchestrator::task_queue::DurableTaskQueue),
    );
    let mut registry = CustomTaskRegistry::new();
    registry.register(
        PREVIEW_ANALYZE_KIND,
        Arc::new(PreviewAnalyzeExecutor::airhouse(
            db.clone(),
            std::sync::Arc::new(agentic_runtime::run_queue::DurableRunQueue),
            crate::contexts(),
            crate::airway_port(&db),
        )),
    );
    let registry = Arc::new(registry);
    let state = Arc::new(RuntimeState::telling_nobody());
    Worker(tokio::spawn(async move {
        let _root = root;
        loop {
            agentic_pipeline::recovery::recover_pending_global_runs(
                db.clone(),
                state.clone(),
                base.clone(),
                resolver.clone(),
                Arc::new(agentic_core::task_router::NoopTaskRouter),
                Some(ws),
                registry.clone(),
                agentic_pipeline::recovery::DrivePolicy::ALL,
            )
            .await;
            oxy_previews::queue::sweep::sweep(&db, &crate::preview_runs_ports()).await;
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }))
}
