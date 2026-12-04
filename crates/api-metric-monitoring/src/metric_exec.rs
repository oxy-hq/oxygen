//! The metric-tree runtime as this surface uses it, through the metric-executor
//! port (`oxy_workspace_request::WorkspaceMetricExecutors`, domain S3-2): the
//! error the analysis ops answer in, the scan resolution, the layer and engine
//! builders, the runner, and the projection's executor factory.
//!
//! What the runtime draws on (the compile ports, the process's Airhouse budget
//! and local DuckDB pool) is the port's, so no handler here carries it, and
//! this crate never names `oxy-workspace-runtime`.

use std::sync::Arc;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use contracts_authz::WorkspaceRole;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_airlayer_compat::layer_source::LayerSource;
use oxy_airlayer_compat::query::rollup_freshness::{RollupFreshness, RunnerPreagg};
use oxy_airlayer_compat::{LoadLayer, MetricTreeRunner, SemanticLayer};
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_workspace_request::{MetricRunnerOptions, MetricScan, WithState, WorkspaceMetricExecutors};
use serde::Deserialize;
use uuid::Uuid;

// The one instance-scope rule, shared with the customer-app twins.
pub use oxy_airlayer_compat::query::instance_scope::{baseline_scope_core, instance_scope_filters};

/// The metric-executor port, as router state carries it.
pub type Executors = Arc<dyn WorkspaceMetricExecutors>;

/// An extractor paired with the metric-executor port from router state.
pub type WithExecutors<E> = WithState<E, Executors>;

/// The error the metric-tree analysis ops answer in.
#[derive(Debug)]
pub enum MetricTreeError {
    LayerLoad(String),
    /// No semantic model is reachable on this node: the workspace has no
    /// compiled revision and this replica has no working copy to fall back to.
    /// Retryable — a compile is enqueued on the way out — so it must not be
    /// flattened into the generic 500 above.
    ScanUnavailable(String),
    NotFound(String),
    /// The request itself is out of range — a caller error, not a failure.
    /// Distinct from [`MetricTreeError::Op`] because that one is logged as a
    /// server error and answered with a generic message, which is exactly
    /// wrong for something the caller can fix by changing a number.
    BadRequest(String),
    Op(String),
}

impl IntoResponse for MetricTreeError {
    fn into_response(self) -> Response {
        let mut retry_after = false;
        let (status, msg) = match &self {
            MetricTreeError::LayerLoad(e) => {
                tracing::error!("metric-tree layer load failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Failed to load semantic model".to_string(),
                )
            }
            MetricTreeError::ScanUnavailable(m) => {
                // Logged, not silent: the "no compiled revision at all" branch
                // leaves no breadcrumb anywhere else, so a workspace stuck
                // un-compiled would be visible to the client and to nobody
                // operating the fleet.
                tracing::warn!("metric-tree scan unavailable: {m}");
                retry_after = true;
                (StatusCode::SERVICE_UNAVAILABLE, m.clone())
            }
            MetricTreeError::NotFound(m) => (StatusCode::NOT_FOUND, m.clone()),
            MetricTreeError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.clone()),
            MetricTreeError::Op(e) => {
                tracing::error!("metric-tree op failed: {e}");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Metric tree operation failed".to_string(),
                )
            }
        };
        if retry_after {
            // A compile is enqueued on the way out; give the client a concrete
            // interval instead of leaving the retry cadence to guesswork.
            return (status, [(axum::http::header::RETRY_AFTER, "5")], msg).into_response();
        }
        (status, msg).into_response()
    }
}

/// `?root=<id>`: the measure to root the returned subtree at.
#[derive(Debug, Deserialize)]
pub struct TreeQuery {
    /// Optional measure id to root the returned subtree at.
    pub root: Option<String>,
}

/// Resolve the scan root for this request: compile boundary first, working
/// copy second — the same resolution `execute_semantic_query` performs.
pub async fn resolve_scan(
    executors: &dyn WorkspaceMetricExecutors,
    source: &dyn WorkspaceSource,
) -> Result<MetricScan, MetricTreeError> {
    executors
        .resolve_scan(source)
        .await
        .map_err(MetricTreeError::ScanUnavailable)
}

/// Parse the workspace's semantic model from an already-resolved scan.
pub fn load_layer_at(scan: &ScanDir) -> Result<SemanticLayer, MetricTreeError> {
    LayerSource::from_parts(scan.directory(), scan.compiled_yaml())
        .load_layer()
        .map_err(|e| MetricTreeError::LayerLoad(e.to_string()))
}

/// A metric-tree runner over `source` for the caller.
pub fn runner(
    executors: &dyn WorkspaceMetricExecutors,
    source: Arc<dyn WorkspaceSource>,
    user_id: Uuid,
    role: WorkspaceRole,
    options: MetricRunnerOptions,
) -> Arc<dyn MetricTreeRunner> {
    executors.runner(source, user_id, role, options)
}

/// The rollup short-circuit for a read surface: a rollup a cycle behind is a
/// late point on a chart, never an assertion about the data.
pub fn serve_stale(
    cache: Option<
        Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>,
    >,
    renewal_threshold_secs: u64,
) -> RunnerPreagg {
    RunnerPreagg {
        cache,
        renewal_threshold_secs,
        freshness: RollupFreshness::ServeStale,
    }
}

/// The rollup short-circuit for a run that persists what it computes (the
/// anomaly scan and its explain): a stale rollup is declined, never served.
pub fn require_fresh(
    cache: Option<
        Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>,
    >,
    renewal_threshold_secs: u64,
) -> RunnerPreagg {
    RunnerPreagg {
        cache,
        renewal_threshold_secs,
        freshness: RollupFreshness::RequireFresh,
    }
}

/// The projection's executor factory
/// (`metric_tree_projection_run::ExecutorFactory`): builds the engine for the
/// layer and the connector-pool executor, on the blocking thread the query
/// runs on.
///
/// Call it on the request's task: the runtime handle and the preview hold are
/// read there, because the blocking thread is off that task.
pub fn projection_executor_factory(
    executors: &dyn WorkspaceMetricExecutors,
    source: Arc<dyn WorkspaceSource>,
    (user_id, role): (Uuid, WorkspaceRole),
    databases: Vec<oxy_airlayer_compat::DatabaseConfig>,
    preagg: RunnerPreagg,
) -> Box<dyn FnOnce(&SemanticLayer) -> Result<Box<QueryExecutor>, String> + Send> {
    let factory = executors.query_executor_factory(source, user_id, role, preagg);
    Box::new(move |layer: &SemanticLayer| factory(layer, databases))
}
