//! The `oxy-api-experiment` integration group — one binary, like every crate's
//! `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a `mod` here
//! rather than a new top-level `tests/*.rs`.
//!
//! These moved out of `oxy-app`'s `platform` group with the code they test:
//! `oxy-app` cannot depend on this crate, so its test binaries can no longer
//! name `oxy_api_experiment::…`.
//!
//! The database-backed modules reuse `oxy-app`'s per-test harness through the
//! `#[path]` below — the same file the `oxy-app` groups include — so every test
//! gets its own database cloned from a per-run template. That puts this binary
//! in nextest's `db-per-test` group (`.config/nextest.toml`), exactly as the
//! `platform` binary was (`simulation_router` no longer builds `api_router(..)`,
//! so it needs no `serial-db` seat of its own). The route-role test moved up to `oxy-server`'s group
//! (decompose TR).
//!
//! `experiment_pricing` and `fixture_layer` `set_current_dir` — the fixture's
//! view SQL reads its CSVs by relative path, and cwd is process-global — so
//! every test that does is `#[serial_test::serial]`, whose lock is global to
//! this binary.

// The experiment estimate tests drive the executor and its warehouse reads in
// one async body, which needs a type-layout depth past the default 128 — the
// same limit, for the same reason, as this crate's own lib.
#![recursion_limit = "256"]

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

mod experiment_pricing;
mod experiment_results;
mod experiment_routes;
mod experiment_runner;
mod fixture_layer;
mod simulation_lifecycle;
mod simulation_router;
mod simulation_routes;

#[path = "../../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

/// The queue the surface enqueues on, as `oxy-server` wires it: the durable
/// task queue (ac1f-5).
pub(crate) fn queue()
-> &'static dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction> {
    &oxy_airconductor::task_queue::DurableTaskQueue
}

/// The experiment jobs' ports as `oxy-server` wires them (domain S3-3): its
/// adapters over a runtime host that queues no compiles and runs no monitors.
fn experiment_ports() -> oxy_api_experiment::ports::ExperimentPorts {
    let host = oxy_workspace_runtime::runtime_host::RuntimeHost::new(
        oxy_workspace_runtime::runtime_host::RuntimeHostParts {
            compile: oxy_compile_runtime::reconcile::enqueue::compile_host(std::sync::Arc::new(
                oxy_airconductor::task_queue::DurableTaskQueue,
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
            llm_call_gate: crate::open_llm_gate::gate(),
        },
    );
    oxy_api_experiment::ports::ExperimentPorts {
        executors: oxy_server::workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
            host.compile().clone(),
            crate::workspace_ports::local_duckdb(),
        ),
        workspaces: oxy_server::surface_contexts::experiment::ExperimentWorkspacesAdapter::port(
            host,
        ),
        anomaly_scans: oxy_server::surface_contexts::experiment::AnomalyScansAdapter::port(),
        tree_fits: oxy_server::surface_contexts::experiment::TreeFitsAdapter::port(),
    }
}
