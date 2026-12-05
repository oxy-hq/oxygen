//! The procedure-run fixture's halves that drive `oxy-api-custom-apps-agent`'s
//! handlers and executor: a serve [`replica`] over the three production
//! routes, the driver ([`drive_once`], [`spawn_driver`]) over the production
//! `ProcedureRunExecutor`, and the run's `started` events. Out of
//! `oxy-api-custom-apps`' `custom_app_procedure_run_fixture` in domain CA3
//! (2026-12-02) with the cases that use them: a surface may not depend on
//! another, not even for tests, so a case that needs both is this group's. The
//! rest of that fixture is `#[path]`-included here as before.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agentic_core::task_executor::CustomTaskRegistry;
use agentic_pipeline::platform::PlatformContext;
use agentic_pipeline::recovery::recover_pending_global_runs;
use agentic_runtime::router::noop_router;
use agentic_runtime::state::RuntimeState;
use axum::Router;
use axum::routing::{get, post};
use oxy_api_custom_apps_agent::automation_run::executor::{ProcedureRunExecutor, STARTED_EVENT};
use oxy_api_custom_apps_agent::automation_run::task::PROCEDURE_RUN_KIND;
use oxy_api_custom_apps_agent::automation_run::{
    cancel_automation_run, poll_automation_run, start_automation_run_with,
};
use oxy_server::app_state::AppState;
use oxy_shared::serve_mode::ServeMode;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::thread_owner::OxyThreadOwnerLookup;
use sea_orm::DatabaseConnection;
use serde_json::Value;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::custom_app_procedure_run_fixture::{CANCEL_ROUTE, POLL_ROUTE, START_ROUTE};

/// One serve replica: the three production handlers over state of its own.
pub(crate) fn replica(db: &DatabaseConnection) -> Router {
    let agentic = agentic_pipeline::state::new_agentic_state(
        CancellationToken::new(),
        db.clone(),
        Arc::new(OxyThreadOwnerLookup::new(db.clone())),
        agentic_runtime::state::RunObservers::none(),
    );
    let state = AppState {
        enterprise: false,
        internal: false,
        mode: ServeMode::Cloud,
        observability: None,
        startup_cwd: PathBuf::new(),
        preagg_cache: None,
        preagg_renewal_threshold_secs: None,
        agentic_state: Some(Arc::new(agentic)),
        semantic_layer_cache: oxy_surface_core::workspace_cache::new_semantic_layer_cache(),
        semantic_engine_cache: oxy_surface_core::workspace_cache::new_semantic_engine_cache(),
        authz: oxy_server_authz::enforcer(),
        compile_host: oxy_compile_runtime::reconcile::enqueue::compile_host(),
        compile_dispatcher: crate::no_compiles::factory(),
        monitoring: crate::no_monitoring::adapters(),
        compiled_revisions: oxy_compile_runtime::compiled_revisions(),
        workspace_opener: crate::workspace_ports::workspace_opener(),
        local_duckdb: crate::workspace_ports::local_duckdb(),
        feature_flags: crate::workspace_ports::feature_flags(),
        metric_usage: crate::workspace_ports::metric_usage(),
        tenancy: crate::workspace_ports::tenancy_membership(),
        platform_db: crate::workspace_ports::platform_db(),
    };
    Router::new()
        .route(
            START_ROUTE,
            post(start_automation_run_with(
                oxy_api_custom_apps::staging_held::held_log(),
            )),
        )
        .route(POLL_ROUTE, get(poll_automation_run))
        .route(CANCEL_ROUTE, post(cancel_automation_run))
        .with_state(oxy_server::driver_seams::custom_apps_agent_state(&state))
}

fn registry(db: &DatabaseConnection) -> Arc<CustomTaskRegistry> {
    let mut registry = CustomTaskRegistry::new();
    registry.register(
        PROCEDURE_RUN_KIND,
        Arc::new(ProcedureRunExecutor {
            db: db.clone(),
            workspaces:
                oxy_server::surface_contexts::custom_apps_agent::AgentWorkspacesAdapter::port(
                    oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                        oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                            compile: oxy_compile_runtime::reconcile::enqueue::compile_host(),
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
                    ),
                ),
            // Production's port over `db`, as `oxy-server` builds it over its
            // `AgenticState` (depth agentic-4 B4).
            automation: agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
                agentic_pipeline::drivers::PipelineDeps {
                    db: db.clone(),
                    runtime: Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
                    router: agentic_runtime::router::noop_router(),
                },
            )
            .automation,
        }),
    );
    Arc::new(registry)
}

/// One pass of the latency worker over `workspace_id`'s Global runs. Returns
/// how many it took in hand.
pub(crate) async fn drive_once(
    db: &DatabaseConnection,
    state: &Arc<RuntimeState>,
    platform: &Arc<OxyProjectContext>,
    workspace_id: Uuid,
) -> usize {
    let platform: Arc<dyn PlatformContext> = platform.clone();
    recover_pending_global_runs(
        db.clone(),
        state.clone(),
        platform,
        Arc::new(agentic_pipeline::platform::IdentityResolver),
        noop_router(),
        Some(workspace_id),
        registry(db),
        // A node that leaves nothing for another: a worker's policy as far as
        // this kind goes, and `OXY_ROLE=all`'s outright.
        agentic_pipeline::recovery::DrivePolicy::ALL,
    )
    .await
}

/// A driver process: its own `RuntimeState`, polling as the latency worker does.
pub(crate) fn spawn_driver(
    db: DatabaseConnection,
    platform: Arc<OxyProjectContext>,
    workspace_id: Uuid,
) -> JoinHandle<()> {
    let state = Arc::new(RuntimeState::telling_nobody());
    tokio::spawn(async move {
        loop {
            drive_once(&db, &state, &platform, workspace_id).await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
}

pub(crate) async fn started_events(db: &DatabaseConnection, run_id: &str) -> Vec<Value> {
    agentic_runtime::crud::get_all_events(db, run_id)
        .await
        .expect("events")
        .into_iter()
        .filter(|event| event.event_type == STARTED_EVENT)
        .map(|event| event.payload)
        .collect()
}
