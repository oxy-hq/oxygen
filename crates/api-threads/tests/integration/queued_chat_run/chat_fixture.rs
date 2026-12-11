//! The chat run's executor as these tests build it, and a claim handed to it —
//! no tests of its own. Used by this group's `queued_chat_run` and by
//! `oxy-server`'s `queued_chat_recovery` (depth E6, 5/5), which each
//! `#[path]`-include it beside `fixture.rs` (`super::fixture`).

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskAssignment;
use agentic_core::task_executor::TaskExecutor;
use agentic_pipeline::queued_run::chat_run_spec;
use oxy_api_threads::chat_run::ChatRunExecutor;
use sea_orm::DatabaseConnection;

pub(crate) fn executor(db: &DatabaseConnection) -> ChatRunExecutor {
    ChatRunExecutor {
        db: db.clone(),
        requesters: crate::requester_contexts::RequesterContextsAdapter::port(
            oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                    compile: oxy_compile_runtime::reconcile::enqueue::compile_host(
                        std::sync::Arc::new(
                            agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                        ),
                    ),
                    dispatcher: std::sync::Arc::new(
                        crate::compile_dispatcher::OxyCompileDispatcherFactory {
                            queue: std::sync::Arc::new(
                                agentic_runtime::orchestrator::task_queue::DurableTaskQueue,
                            ),
                        },
                    ),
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
        analytics: analytics(db),
    }
}

/// The analytics driver port over `db`, as `oxy-server` builds it over its
/// `AgenticState` (`agentic_surface::drivers_for`): production's
/// `PipelineDrivers`, never a fake, so an attempt here starts the real
/// pipeline through the port.
pub(crate) fn analytics(
    db: &DatabaseConnection,
) -> std::sync::Arc<dyn agentic_runtime::drivers::AnalyticsRuns> {
    agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
        agentic_pipeline::drivers::PipelineDeps {
            db: db.clone(),
            runtime: std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
            router: agentic_core::task_router::noop_router(),
        },
    )
    .analytics
}

/// Hand `run_id`'s claim to the executor, as a worker that claimed it would.
pub(crate) async fn claim(db: &DatabaseConnection, run_id: &str) -> ExecutingTask {
    executor(db)
        .execute(TaskAssignment {
            task_id: run_id.to_string(),
            parent_task_id: None,
            run_id: run_id.to_string(),
            spec: chat_run_spec(),
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        })
        .await
        .expect("the executor accepts its own kind")
}
