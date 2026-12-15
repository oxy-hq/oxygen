//! The decision ports for tests that read no semantic model: the production adapters
//! (`oxy-server`'s `decision_ports.rs`) over a runtime host whose compile ports never
//! compile and whose monitoring ports refuse every use (`no_compiles`, `no_monitoring`). Shared by the unit tests (`#[path]` from
//! `src/lib.rs`) and the integration group.

use oxy_workspace_runtime::runtime_host::RuntimeHost;

pub(crate) fn ports() -> oxy_surface_core::decision_ports::DecisionPorts {
    crate::decision_ports::decision_ports(
        RuntimeHost::new(oxy_workspace_runtime::runtime_host::RuntimeHostParts {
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
        }),
        crate::workspace_ports::tenancy_membership(),
        std::sync::Arc::new(NoFrozenRuns),
        std::sync::Arc::new(oxy_airconductor::task_queue::DurableTaskQueue),
    )
}

/// No experiment names any run: the experiments surface is not in this test crate.
pub(crate) struct NoFrozenRuns;

#[async_trait::async_trait]
impl oxy_surface_core::decision_ports::DecisionExperiments for NoFrozenRuns {
    async fn frozen_runs(
        &self,
        _: &sea_orm::DatabaseConnection,
        _: uuid::Uuid,
    ) -> Result<std::collections::HashSet<uuid::Uuid>, String> {
        Ok(Default::default())
    }
}

/// The custom-app port of [`ports`], for tests that need it by `'static` reference.
pub(crate) fn apps() -> &'static dyn oxy_surface_core::decision_ports::DecisionApps {
    shared().apps.as_ref()
}

/// [`ports`], built once for the test binary.
pub(crate) fn shared() -> &'static oxy_surface_core::decision_ports::DecisionPorts {
    static PORTS: std::sync::OnceLock<oxy_surface_core::decision_ports::DecisionPorts> =
        std::sync::OnceLock::new();
    PORTS.get_or_init(ports)
}
