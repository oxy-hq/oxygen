//! The metric-executor port (domain S3-2, DOMAIN-DESIGN §19.5): what a
//! metric-tree surface resolves the semantic scan through and builds its
//! runner and query executors from, without naming `oxy-workspace-runtime`.
//!
//! Every type here is kernel vocabulary: the workspace source (`oxy-config`),
//! the caller's workspace role (`entity`), the airlayer engine, layer, runner
//! trait and executor (`oxy-airlayer-compat`), and the rollup short-circuit
//! (`agentic-semantic`). What resolution and connects draw on (the compile
//! ports, the process's Airhouse budget and local DuckDB pool) is the
//! implementation's, so a surface no longer carries them.
//!
//! One production implementation, `oxy-server`'s `WorkspaceMetricExecutorsAdapter`
//! (`crates/server/src/workspace_metric_executors.rs`), over the workspace
//! runtime's scan resolution, `OxyMetricTreeRunner` and executor builders.
//! A surface takes it as a required field of its state.

use std::sync::Arc;

use async_trait::async_trait;
use entity::workspace_members::WorkspaceRole;
use oxy_airlayer_compat::engine::metric_tree_ops::{QueryExecutor, SharedLayer};
use oxy_airlayer_compat::query::rollup_freshness::RunnerPreagg;
use oxy_airlayer_compat::{
    DatabaseConfig, DatasourceDialectMap, MetricTreeRunner, SemanticEngine, SemanticEngineCache,
    SemanticLayer,
};
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkspaceSource;
use uuid::Uuid;

/// The semantic scan a request resolved: compile boundary first, working copy
/// second.
#[derive(Clone)]
pub struct MetricScan {
    /// The scan root. It owns the materialised semantic model, so it must
    /// outlive the run that reads it.
    pub scan: ScanDir,
    /// The revision the scan actually READ, `None` for the working copy: the
    /// engine cache's key, never the request's pin.
    pub source_revision: Option<Uuid>,
    /// The workspace's configured databases as airlayer configs, read from
    /// the same source, so the engine, the dialect and the executor agree.
    pub databases: Vec<DatabaseConfig>,
}

/// How a runner reads: the compile-boundary scan it is pinned to (`None`:
/// the workspace's own), the shared engine cache with the scan's revision,
/// and its rollup short-circuit.
#[derive(Clone, Default)]
pub struct MetricRunnerOptions {
    pub scan: Option<ScanDir>,
    pub engine_cache: Option<(Arc<SemanticEngineCache>, Option<Uuid>)>,
    pub preagg: RunnerPreagg,
}

/// Builds a query executor on the blocking thread a metric-tree op runs on.
/// Made on the request's task, which is where the preview write hold and the
/// runtime handle are read.
///
/// It builds the engine for the layer it is handed, per request: the layer
/// is the request's own (augmented for an opportunity, or the projection's),
/// so it shares nothing with the workspace's cached engine. The error is the
/// engine build's message.
pub type QueryExecutorFactory = Box<
    dyn FnOnce(&SemanticLayer, Vec<DatabaseConfig>) -> Result<Box<QueryExecutor>, String> + Send,
>;

/// [`QueryExecutorFactory`] for a drill, which rebuilds the engine from the
/// shared layer on every query.
pub type DrillExecutorFactory = Box<
    dyn FnOnce(SharedLayer, DatasourceDialectMap, Vec<DatabaseConfig>) -> Box<QueryExecutor> + Send,
>;

/// Builds a query executor over an engine the caller built and caches itself,
/// on the blocking thread a metric-tree op runs on. Made on the caller's task,
/// like [`QueryExecutorFactory`].
///
/// For a reader that keeps its own engine cache keyed by the revision its scan
/// read (the experiment jobs): the engine is shared, never rebuilt per query.
pub type EngineExecutorFactory =
    Box<dyn FnOnce(Arc<SemanticEngine>, Vec<DatabaseConfig>) -> Box<QueryExecutor> + Send>;

/// The metric-tree runtime a surface reads through.
#[async_trait]
pub trait WorkspaceMetricExecutors: Send + Sync {
    /// The request's semantic scan, or the reason no model is readable on
    /// this node.
    async fn resolve_scan(&self, source: &dyn WorkspaceSource) -> Result<MetricScan, String>;

    /// A metric-tree runner over `source` for the caller. Built on the
    /// request's task, so it holds writes inside a workspace preview.
    fn runner(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        options: MetricRunnerOptions,
    ) -> Arc<dyn MetricTreeRunner>;

    /// The connector-pool query executor's factory.
    fn query_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> QueryExecutorFactory;

    /// The drill query executor's factory.
    fn drill_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> DrillExecutorFactory;

    /// The query executor's factory over a prebuilt engine.
    fn engine_executor_factory(
        &self,
        source: Arc<dyn WorkspaceSource>,
        user_id: Uuid,
        role: WorkspaceRole,
        preagg: RunnerPreagg,
    ) -> EngineExecutorFactory;
}
