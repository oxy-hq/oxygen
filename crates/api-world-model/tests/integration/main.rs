//! The `oxy-api-world-model` integration group — one binary, like every crate's
//! `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a `mod` here
//! rather than a new top-level `tests/*.rs`.
//!
//! `world_model_cross_pod` moved out of `oxy-app`'s `platform` group with the
//! feed's read half: `oxy-app` cannot depend on this crate, so its test binaries
//! can no longer name the tailer or the bus.
//!
//! It reuses `oxy-app`'s per-test harness through the `#[path]` below — the same
//! file the `oxy-app` groups include — so every test gets its own database
//! cloned from a per-run template. That puts this binary in nextest's
//! `db-per-test` group (`.config/nextest.toml`), as the `platform` binary was.

#[path = "../../../test-utils/harness/mod.rs"]
mod common;

mod diskless_fixture;
mod world_model_cross_pod;
// Moved from `oxy-api-custom-apps`' group with the graph handlers it drives.
mod world_model_diskless;
// Moved from `oxy-app`'s `platform` group with the Toast webhook (2026-11-15):
// it drives `toast_webhook::load_toast_config`, which `oxy-app` can no longer
// name. A top-level file, so `oxy-app`'s `shared_db_registry` scan sees it.
mod toast_webhook_compile_boundary;

#[path = "../../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

#[path = "../../../server/src/workspace_metric_executors.rs"]
// The real metric-executor port (domain S3-2), as `oxy-server` wires it.
mod workspace_metric_executors;
#[path = "../../../server/src/workspace_sql.rs"]
// The real workspace SQL port (domain S3-1), as `oxy-server` wires it.
mod workspace_sql;

/// The graph handlers' metric-executor port, as `oxy-server` builds it.
fn executors() -> oxy_api_world_model::Executors {
    workspace_metric_executors::WorkspaceMetricExecutorsAdapter::port(
        oxy_compile_runtime::reconcile::enqueue::compile_host(),
        workspace_ports::local_duckdb(),
    )
}

/// The graph handlers' workspace SQL port, as `oxy-server` builds it.
fn sql() -> oxy_api_world_model::Sql {
    workspace_sql::WorkspaceSqlAdapter::port(workspace_ports::local_duckdb())
}
