//! The surfaces' context ports (domain S3-3, DOMAIN-DESIGN §19.3/§19.4): each
//! surface declares the small driven port it opens a workspace through, in
//! its own `ports` module, and this module holds the one production adapter
//! of each, over the workspace runtime.
//!
//! The adapters stay here for good: a surface's trait is foreign to the
//! workspace runtime's types, and the runtime may never name a surface, so
//! only the composition root can implement one over the other.

pub mod build_checks;
pub mod custom_apps;
pub mod custom_apps_agent;
pub mod custom_apps_agent_preview_runs;
pub mod custom_apps_functions;
pub mod documents;
pub mod eval;
pub mod experiment;
pub mod health;
pub mod previews;
pub mod semantic;
pub mod session_insights;
pub mod slack;
pub mod threads;
pub mod world_model;

use oxy_workspace_runtime::runtime_host::{RuntimeHost, RuntimeHostParts};

/// The workspace runtime's host over the router state's host ports, as each
/// surface built it for itself before its port: the Airhouse ceiling is the
/// boot config's, read when the adapter is built. (Over app-core's
/// `RuntimePorts` until domain S2-h2 deleted that copy of the same fields.)
pub fn host_of(state: &crate::app_state::AppState) -> RuntimeHost {
    RuntimeHost::new(RuntimeHostParts {
        compile: state.compile_host.clone(),
        dispatcher: state.compile_dispatcher.clone(),
        monitoring: state.monitoring.clone(),
        revisions: state.compiled_revisions.clone(),
        pool_ceiling: oxy_surface_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
        workspace_opener: state.workspace_opener.clone(),
        local_duckdb: state.local_duckdb,
        feature_flags: state.feature_flags,
        metric_usage: state.metric_usage,
        llm_call_gate: crate::llm_call_gate::PgLlmCallGate::process_pool(),
    })
}
