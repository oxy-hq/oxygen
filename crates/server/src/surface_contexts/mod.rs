//! The surfaces' context ports (domain S3-3, DOMAIN-DESIGN §19.3/§19.4): each
//! surface declares the small driven port it opens a workspace through, in
//! its own `ports` module, and this module holds the one production adapter
//! of each, over the workspace runtime.
//!
//! The adapters stay here for good: a surface's trait is foreign to the
//! workspace runtime's types, and the runtime may never name a surface, so
//! only the composition root can implement one over the other.

pub mod build_checks;
pub mod documents;
pub mod eval;
pub mod experiment;
pub mod health;
pub mod semantic;
pub mod slack;
pub mod threads;
pub mod world_model;

use oxy_workspace_runtime::runtime_host::{RuntimeHost, RuntimeHostParts};

/// The workspace runtime's host over the router's runtime ports, as each
/// surface built it for itself before its port: the Airhouse ceiling is the
/// boot config's, read when the adapter is built.
pub(crate) fn host_of(ports: &oxy_app_core::sub_states::RuntimePorts) -> RuntimeHost {
    RuntimeHost::new(RuntimeHostParts {
        compile: ports.compile_host.clone(),
        dispatcher: ports.compile_dispatcher.clone(),
        monitoring: ports.monitoring.clone(),
        revisions: ports.compiled_revisions.clone(),
        pool_ceiling: oxy_app_core::config::BootConfig::current()
            .airhouse_pool
            .ceiling(),
        workspace_opener: ports.workspace_opener.clone(),
        local_duckdb: ports.local_duckdb,
        feature_flags: ports.feature_flags,
        metric_usage: ports.metric_usage,
    })
}
