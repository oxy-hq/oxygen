//! The shared DB harness for this crate's in-source (`#[cfg(test)]`) tests:
//! [`oxy_test_utils::db::test_db`] with the runtime migrator, as `oxy-app`'s
//! `server::test_support` names it. The preview platform's tests came down
//! with it from `oxy-app` (W5, 2026-11-22) and kept their call sites.

pub(crate) use oxy_test_utils::db::SKIP_MSG;

/// [`oxy_test_utils::db::test_db`] with the runtime migrator.
pub(crate) async fn test_db() -> Option<sea_orm::DatabaseConnection> {
    oxy_test_utils::db::test_db::<agentic_runtime::migration::RuntimeMigrator>().await
}

/// The host a test context carries: the real compile runtime's lazy compile,
/// the one `oxy-server` wires (depth E3).
pub(crate) fn host() -> crate::runtime_host::RuntimeHost {
    crate::runtime_host::RuntimeHost::new(crate::runtime_host::RuntimeHostParts {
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
    })
}
