//! The one production implementation of the metric-executor port
//! ([`oxy_workspace_request::WorkspaceMetricExecutors`], domain S3-2): the
//! workspace runtime's scan resolution, `OxyMetricTreeRunner` and executor
//! builders, with what they draw on (the compile ports, the process's Airhouse
//! budget and local DuckDB pool) held here so a surface never carries them.
//!
//! It lives in `oxy-server` because the workspace runtime is still a domain
//! crate (`t2`) and may not name `oxy-workspace-request`. Test crates
//! `#[path]`-include this file, so a test state carries the same port
//! production does.

use std::sync::Arc;

use entity::workspace_members::WorkspaceRole;
use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::query::rollup_freshness::RunnerPreagg;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_workspace_request::{
    DrillExecutorFactory, EngineExecutorFactory, MetricRunnerOptions, MetricScan,
    QueryExecutorFactory, WorkspaceMetricExecutors,
};
use oxy_workspace_runtime::connector::{ConnectPolicy, ConnectPorts};
use oxy_workspace_runtime::metric_tree_runner::{
    OxyMetricTreeRunner, build_drill_query_executor, build_query_executor,
};
use uuid::Uuid;

/// [`WorkspaceMetricExecutors`] over the workspace runtime.
pub struct WorkspaceMetricExecutorsAdapter {
    compile: oxy_compile::CompileHost,
    ports: ConnectPorts,
}

impl WorkspaceMetricExecutorsAdapter {
    /// The port over `compile` (what the scan resolves the compile boundary
    /// through), the process's Airhouse budget (read from the boot config, as
    /// every `RuntimeHost` reads it) and `local_duckdb`.
    pub fn port(
        compile: oxy_compile::CompileHost,
        local_duckdb: &'static dyn agentic_connector::LocalDuckDb,
    ) -> Arc<dyn WorkspaceMetricExecutors> {
        Arc::new(Self {
            compile,
            ports: ConnectPorts {
                ceiling: oxy_app_core::config::BootConfig::current()
                    .airhouse_pool
                    .ceiling(),
                local_duckdb,
            },
        })
    }

    /// This request's connect policy: its preview write hold, read on the
    /// request's task, and the ports.
    fn connect_now(&self) -> ConnectPolicy {
        ConnectPolicy::new(oxy_workspace_runtime::write_hold::active(), self.ports)
    }
}

#[async_trait::async_trait]
impl WorkspaceMetricExecutors for WorkspaceMetricExecutorsAdapter {
    async fn resolve_scan(&self, source: &dyn WorkspaceSource) -> Result<MetricScan, String> {
        let resolved =
            oxy_workspace_runtime::scan_source::resolve_query_scan_source(source, &self.compile)
                .await
                .map_err(|e| e.message())?;
        Ok(MetricScan {
            source_revision: resolved.source_revision(source),
            databases: oxy_workspace_runtime::metric_tree_exec::workspace_databases(source),
            scan: resolved.scan,
        })
    }

    fn runner(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        options: MetricRunnerOptions,
    ) -> Arc<dyn MetricTreeRunner> {
        let MetricRunnerOptions {
            scan,
            engine_cache,
            preagg,
        } = options;
        let mut runner = OxyMetricTreeRunner::new(source, user_id, role, self.ports);
        if let Some(scan) = scan {
            runner = runner.with_scan(scan);
        }
        if let Some((cache, source_revision)) = engine_cache {
            runner = runner.with_engine_cache(cache, source_revision);
        }
        Arc::new(runner.with_preagg_ctx(preagg))
    }

    fn query_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> QueryExecutorFactory {
        let handle = tokio::runtime::Handle::current();
        let connect = self.connect_now();
        Box::new(
            move |layer: &oxy_airlayer_compat::SemanticLayer,
                  databases: Vec<oxy_airlayer_compat::DatabaseConfig>| {
                // The runtime's per-request engine (`metric_tree_exec::build_engine`,
                // which the one-door guard allows for a layer the request owns).
                let engine = Arc::new(
                    oxy_workspace_runtime::metric_tree_exec::build_engine(
                        layer.clone(),
                        &databases,
                    )
                    .map_err(|e| match e {
                        oxy_workspace_runtime::metric_tree_exec::MetricTreeError::Op(m) => m,
                        other => format!("{other:?}"),
                    })?,
                );
                Ok(build_query_executor(
                    engine, databases, source, user_id, role, handle, preagg, connect,
                ))
            },
        )
    }

    fn drill_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> DrillExecutorFactory {
        let handle = tokio::runtime::Handle::current();
        let connect = self.connect_now();
        Box::new(
            move |shared_layer: oxy_airlayer_compat::engine::metric_tree_ops::SharedLayer,
                  dialects: oxy_airlayer_compat::DatasourceDialectMap,
                  databases: Vec<oxy_airlayer_compat::DatabaseConfig>| {
                build_drill_query_executor(
                    shared_layer,
                    dialects,
                    databases,
                    source,
                    user_id,
                    role,
                    handle,
                    preagg,
                    connect,
                )
            },
        )
    }

    fn engine_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> EngineExecutorFactory {
        let handle = tokio::runtime::Handle::current();
        let connect = self.connect_now();
        Box::new(
            move |engine: Arc<oxy_airlayer_compat::SemanticEngine>,
                  databases: Vec<oxy_airlayer_compat::DatabaseConfig>| {
                build_query_executor(
                    engine, databases, source, user_id, role, handle, preagg, connect,
                )
            },
        )
    }
}
