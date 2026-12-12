//! The metric tree's executor-facing core: what the IDE's metric-tree handlers
//! (`oxy-api-metric-monitoring`) and their customer-app twins
//! (`oxy-api-custom-apps-agent`'s `data_plane::metric_tree*`, through
//! `oxy-server`'s `WorkspaceMetricExecutors` adapter) share, and what neither
//! surface may hold for the other (S3: a surface never imports another).
//!
//! Beside [`crate::metric_tree_runner`], whose executor it drives: the error the
//! analysis ops answer in, the scan resolution (compile boundary first, working
//! copy second), the layer and engine builders, the workspace's airlayer
//! database configs and the one instance-scope rule. Platform runtime, not metric-tree logic: the computation
//! itself, the projection's validate-query-fit pipeline included (depth E9c),
//! lives in `oxy-metric-monitoring`, which this crate does not depend on for
//! any of it. Surfaces import it from here (through the prelude's
//! `metric_tree_exec` until decompose R1).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

use oxy_config::workspace_source::{WorkspaceConfig, WorkspaceSource};

use crate::metric_tree_runner::OxyMetricTreeRunner;
use crate::scan_source::{QueryScanSource, resolve_query_scan_source};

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
                // leaves no breadcrumb anywhere else (`resolve_query_scan_source`
                // only warns when a materialise actually failed), so a workspace
                // stuck un-compiled would be visible to the client and to nobody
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

/// Resolve the scan root for this request: compile boundary first, working copy
/// second — the same resolution `execute_semantic_query` performs.
///
pub async fn resolve_scan(
    workspace_manager: &dyn WorkspaceSource,
    compile: &oxy_compile::CompileHost,
) -> Result<QueryScanSource, MetricTreeError> {
    resolve_query_scan_source(workspace_manager, compile)
        .await
        .map_err(|e| MetricTreeError::ScanUnavailable(e.message()))
}

/// Parse the workspace's semantic model from an already-resolved scan.
pub fn load_layer_at(
    scan: &oxy_config::scan_dir::ScanDir,
) -> Result<oxy_airlayer_compat::SemanticLayer, MetricTreeError> {
    OxyMetricTreeRunner::load_layer_at(scan).map_err(|e| MetricTreeError::LayerLoad(e.to_string()))
}

/// The airlayer database configs for the workspace.
pub fn workspace_databases(
    workspace_manager: &dyn WorkspaceConfig,
) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
    OxyMetricTreeRunner::list_databases_sync(workspace_manager)
}

/// Build the airlayer `SemanticEngine` for the workspace, with dialects
/// resolved from the configured databases.
pub fn build_engine(
    layer: oxy_airlayer_compat::SemanticLayer,
    databases: &[oxy_airlayer_compat::DatabaseConfig],
) -> Result<oxy_airlayer_compat::SemanticEngine, MetricTreeError> {
    oxy_airlayer_compat::build_engine(layer, databases)
        .map_err(|e| MetricTreeError::Op(e.to_string()))
}

/// The one instance-scope rule ([`baseline_scope_core`], and
/// [`instance_scope_filters`] beneath it): `oxy_airlayer_compat::query::instance_scope`'s
/// since domain S3-2, so a surface reads it without naming this crate;
/// re-exported here at its old path.
pub use oxy_airlayer_compat::query::instance_scope::{baseline_scope_core, instance_scope_filters};

#[cfg(test)]
#[path = "metric_tree_exec_tests.rs"]
mod tests;
