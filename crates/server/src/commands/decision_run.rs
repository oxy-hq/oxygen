//! `oxy decision-run`: one decision run in a process of its own, started by the worker
//! that claimed it (`oxy_api_decision::decision::isolation`). Hidden: nobody runs it by hand.
//!
//! It boots what a run reads through, as `oxy worker` does (config, role, database, master
//! key, feature flags, the observability sinks), but claims nothing off the queue and runs
//! no migrations: the worker that spawned it already did.

use crate::router::SurfaceSeams;
use oxy_shared::errors::OxyError;

/// Arguments for the hidden `oxy decision-run` command: none, the payload comes on stdin.
#[derive(clap::Parser, Debug, Clone)]
pub struct DecisionRunArgs {}

pub async fn run_decision_run(_args: DecisionRunArgs, seams: SurfaceSeams) -> Result<(), OxyError> {
    let fail = |what: &str, e: String| OxyError::RuntimeError(format!("decision-run: {what}: {e}"));
    crate::boot_config::init().map_err(|e| fail("config", e))?;
    crate::role_manifest::init_process_role_from_env_with_default(
        crate::role_manifest::Role::Worker,
    );
    oxy_commands::worker::require_database_url()?;
    crate::shared_state_check::load_master_key()
        .await
        .map_err(|e| fail("master key", e))?;
    oxy_commands::boot::init_feature_flags().await?;
    crate::observability_boot::finalize().await;
    oxy_surface_core::seams::install_decision_runs(seams.decision_runs);
    let db = oxy_platform::db::establish_connection().await?;
    // The run's module reads through the data-plane query executor, whose driver ports
    // need a runtime and a router; a child claims nothing, so it gets its own runtime
    // state and a router that routes nowhere.
    let drivers = agentic_pipeline::drivers::PipelineDrivers::agentic_drivers(
        agentic_pipeline::drivers::PipelineDeps {
            db: db.clone(),
            // A CLI process never installed the run notices, so its runs
            // tell nobody, as they did before the observers became a value.
            runtime: std::sync::Arc::new(agentic_runtime::state::RuntimeState::telling_nobody()),
            router: agentic_core::task_router::noop_router(),
        },
    );
    let host = crate::custom_apps_seams::decision_host(&drivers);
    // The child writes the run's `done` row, so it queues the run's Airdynamic records.
    let run_queue = crate::runtime_host::run_queue();
    oxy_api_decision::run_isolated_child(db, host, crate::runtime_host::decision_ports(), run_queue)
        .await
        .map_err(|e| fail("run", e))
}
