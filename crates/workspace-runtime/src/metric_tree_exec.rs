//! The metric tree's executor-facing core: what the IDE's metric-tree handlers
//! (`oxy-api-metric-monitoring`) and their customer-app twins
//! (`oxy-api-custom-apps`' `data_plane::metric_tree*`) share, and what neither
//! surface may hold for the other (S3: a surface never imports another).
//!
//! Beside [`crate::metric_tree_runner`], whose executor it drives: the error the
//! analysis ops answer in, the scan resolution (compile boundary first, working
//! copy second), the layer and engine builders, the workspace's airlayer
//! database configs, the one instance-scope rule, and the projection's
//! executor factory. Platform runtime, not metric-tree logic: the computation
//! itself, the projection's validate-query-fit pipeline included (depth E9c),
//! lives in `oxy-metric-monitoring`, which this crate does not depend on for
//! any of it. Surfaces import it from here (through the prelude's
//! `metric_tree_exec` until decompose R1).

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use uuid::Uuid;

use agentic_semantic::refresh_key_cache::RefreshKeyCache;
use entity::workspace_members::WorkspaceRole;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_config::workspace_source::{WorkspaceConfig, WorkspaceSource};

use crate::metric_tree_runner::{OxyMetricTreeRunner, RunnerPreagg, build_query_executor};
use crate::preagg_context::RollupFreshness;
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

#[derive(Debug, Deserialize)]
pub struct TreeQuery {
    /// Optional measure id to root the returned subtree at.
    pub root: Option<String>,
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

/// The rule, once, for both surfaces.
///
/// The `projects/` twin needs the same decision in a different error currency
/// (a `Response`, not a `MetricTreeError`), so the rule lives here and each
/// caller supplies only the wrapping. Two copies of *this* is what a scope that
/// silently drops on one surface and errors on the other would look like.
///
/// Returns the message on failure rather than an error type, so neither
/// currency leaks into the other's module.
///
/// `instance` is the request's `(entity, key)`: the metric-monitoring
/// `BaselineInstance` spelled in plain strings, so this rule needs nothing from
/// that domain (depth E9c). Its signature is the projection's `ScopeFn`, which
/// both projection surfaces pass this function as.
pub fn baseline_scope_core(
    layer: &oxy_airlayer_compat::SemanticLayer,
    instance: Option<(&str, &str)>,
) -> Result<Vec<oxy_airlayer_compat::engine::query::QueryFilter>, String> {
    let Some((entity, key)) = instance else {
        return Ok(Vec::new());
    };
    instance_scope_filters(layer, entity, key).ok_or_else(|| {
        format!("cannot scope to '{key}': no entity named '{entity}' in the semantic layer")
    })
}

/// An instance scope as airlayer `QueryFilter`s, for callers that drive the
/// engine directly rather than through a `SemanticQueryConfig` (the metric-tree
/// ops). The one instance-scope rule: [`baseline_scope_core`] and the IDE's
/// `oxy-api-metric-monitoring` breakdowns both read it from here. It lived in
/// `oxy_world_model::graph` until depth E1, whose only use of it was these
/// metric-tree surfaces; moving it here took workspace-runtime off that domain.
///
/// Pins the entity's **own** view by primary key — `cities.city = 'Amsterdam'` —
/// and leaves the join to airlayer, exactly as the world model's per-instance
/// measure queries do. That is what makes it work for a measure declared
/// several hops away: `orders` has no `city` key of its own, but the join graph
/// resolves `orders → stores → cities`, and every hop is many-to-one so nothing
/// fans out.
///
/// Deliberately *not* the world model's `instance_filter_for_view`, which pins
/// the *target* view through a direct foreign key. That is the right rule for a
/// breakdown, which values one view at a time and can mark an unreachable view
/// unvalued. Here it would refuse every measure more than one hop from the
/// entity — which is most of what a city or region instance lists.
///
/// `key` is the instance key as the world-model API spells it: a JSON array for
/// a composite key, else a bare scalar. A single value pins the first primary
/// key column; several are zipped with the key columns in order. `None` means
/// the entity has no primary view to pin.
pub fn instance_scope_filters(
    layer: &oxy_airlayer_compat::SemanticLayer,
    entity: &str,
    key: &str,
) -> Option<Vec<oxy_airlayer_compat::engine::query::QueryFilter>> {
    use oxy_airlayer_compat::engine::query::{FilterOperator, QueryFilter};
    use oxy_airlayer_compat::schema::models::EntityType;

    let (view, primary) = layer.views.iter().find_map(|v| {
        v.entities
            .iter()
            .find(|e| e.entity_type == EntityType::Primary && e.name == entity)
            .map(|e| (v, e))
    })?;
    let pk_cols = primary.get_keys();
    let key_values: Vec<String> =
        serde_json::from_str::<Vec<String>>(key).unwrap_or_else(|_| vec![key.to_string()]);

    let eq = |col: &str, value: &str| QueryFilter {
        member: Some(format!("{}.{col}", view.name)),
        operator: Some(FilterOperator::Equals),
        values: vec![value.to_string()],
        and: None,
        or: None,
    };
    Some(if key_values.len() == 1 {
        let first = pk_cols.first().map(String::as_str).unwrap_or_default();
        vec![eq(first, &key_values[0])]
    } else {
        pk_cols
            .iter()
            .zip(&key_values)
            .map(|(c, v)| eq(c, v))
            .collect()
    })
}

// ── Projection ─────────────────────────────────────────────────────────────

/// Everything a projection needs to reach the warehouse, gathered by whichever
/// surface owns the request.
///
/// The two callers differ only in these fields: the IDE reads the workspace's
/// own scan path, the caller's role and the pre-aggregation cache the
/// middleware attached, while the customer-app surface pins the layer to the
/// compile-boundary tempdir and enters read-only with no pre-agg cache of its
/// own. Everything downstream — validation, seasonality resolution, the query,
/// the fit — is `oxy_metric_monitoring::metric_tree_projection_run::run_projection`,
/// one code path, which is what stops the SDK's curves from drifting from the
/// canvas's. This struct becomes its executor factory.
pub struct ProjectionExec {
    /// The workspace, read-only, as the read port (depth G5b).
    pub workspace_manager: std::sync::Arc<dyn WorkspaceSource>,
    pub user_id: Uuid,
    pub role: WorkspaceRole,
    /// Semantic scan path the executor resolves views against.
    pub preagg_cache: Option<std::sync::Arc<std::sync::RwLock<RefreshKeyCache>>>,
    pub preagg_renewal_threshold_secs: u64,
    /// What the executor's connects draw on: the Airhouse connection budget
    /// and the local DuckDB pool (depth G5b).
    pub ports: crate::connector::ConnectPorts,
}

impl ProjectionExec {
    /// The projection's executor factory (`metric_tree_projection_run::ExecutorFactory`):
    /// builds the engine for the layer and the connector-pool executor, on the
    /// blocking thread the query runs on.
    ///
    /// Call it on the request's task: the runtime handle and the preview hold
    /// are read here, because the blocking thread is off that task.
    pub fn executor_factory(
        self,
    ) -> Box<
        dyn FnOnce(&oxy_airlayer_compat::SemanticLayer) -> Result<Box<QueryExecutor>, String>
            + Send,
    > {
        let ProjectionExec {
            workspace_manager,
            user_id,
            role,
            preagg_cache,
            preagg_renewal_threshold_secs,
            ports,
        } = self;
        let handle = tokio::runtime::Handle::current();
        let connect = crate::connector::ConnectPolicy::new(crate::write_hold::active(), ports);
        let preagg = RunnerPreagg {
            cache: preagg_cache,
            renewal_threshold_secs: preagg_renewal_threshold_secs,
            // A read surface: a projection is a curve drawn from the data, so a
            // rollup a cycle behind is a late point on a chart, never an assertion.
            freshness: RollupFreshness::ServeStale,
        };
        Box::new(move |layer: &oxy_airlayer_compat::SemanticLayer| {
            let databases = workspace_databases(&*workspace_manager);
            let engine = std::sync::Arc::new(build_engine(layer.clone(), &databases).map_err(
                |e| match e {
                    MetricTreeError::Op(m) => m,
                    other => format!("{other:?}"),
                },
            )?);
            Ok(build_query_executor(
                engine,
                databases,
                workspace_manager,
                user_id,
                role,
                handle,
                preagg,
                connect,
            ))
        })
    }
}

#[cfg(test)]
#[path = "metric_tree_exec_tests.rs"]
mod tests;
