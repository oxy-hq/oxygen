//! Building a workspace's semantic layer, engine and query executor for one
//! panel query. Nothing here is pricing-specific; it is the recipe
//! `run_baseline_query` (`oxy-api-metric-monitoring`'s `metric_tree`) uses,
//! minus the HTTP request: the executor through the metric-executor port,
//! the layer straight from the scan.

use std::sync::{Arc, LazyLock};

use contracts_authz::WorkspaceRole;
use oxy_airlayer_compat::SemanticLayer;
use oxy_airlayer_compat::engine::metric_tree_ops::QueryExecutor;
use oxy_airlayer_compat::{LoadLayer, layer_source::LayerSource};
use oxy_shared::errors::OxyError;
use oxy_workspace_request::EngineExecutorFactory;
use sea_orm::DatabaseConnection;

use super::panel::{PanelContext, PanelRefusal, revision_refusal};
use crate::ports::{CompiledWorkspace, ExperimentPorts, OpenRefusal};
use oxy_airlayer_compat::{DatabaseConfig, SemanticEngine};
use oxy_app_core::workspace_cache::{SemanticEngineCache, new_semantic_engine_cache};
use oxy_workspace_request::SemanticEngineCacheCtx;

/// One cache for the process's price jobs. A worker has no `AppState` to carry
/// the request path's cache (see the note in `crates/server/src/commands/worker.rs`), and the
/// price job reads one promoted revision, which is exactly what the key names.
static ENGINE_CACHE: LazyLock<Arc<SemanticEngineCache>> = LazyLock::new(new_semantic_engine_cache);

pub(super) struct Opened {
    pub layer: SemanticLayer,
    engine: Arc<SemanticEngine>,
    databases: Vec<DatabaseConfig>,
    /// The executor's factory, made on the job's task (the metric-executor
    /// port, domain S3-3): reading only (`Viewer`), with no rollup
    /// short-circuit.
    executor: EngineExecutorFactory,
}

impl Opened {
    /// The layer, and a warehouse executor for the user the factory was made
    /// for, reading only (`Viewer`), with no rollup short-circuit: a placebo
    /// priced off a stale rollup would freeze the staleness into
    /// `mde_at_proposal`. Consumes `self` because the executor owns the
    /// workspace.
    pub(super) fn into_executor(self) -> (SemanticLayer, Box<QueryExecutor>) {
        let executor = (self.executor)(self.engine, self.databases);
        (self.layer, executor)
    }
}

fn workspace_fault(what: &str, e: impl std::fmt::Display) -> OxyError {
    PanelRefusal::Workspace(format!("{what}: {e}")).into()
}

/// Open `ctx`'s workspace for `ctx.requested_by`, on the job's task: the
/// executor's factory is made here, so it reads this task's runtime handle.
/// A worker holds no request-scoped preview write hold; this job only reads.
pub(super) async fn open(
    db: &DatabaseConnection,
    ctx: &PanelContext,
    ports: &ExperimentPorts,
) -> Result<Opened, OxyError> {
    // The promoted revision only: pricing judges the workspace, it does not serve it.
    let CompiledWorkspace { source, scan } = ports
        .workspaces
        .open_compiled(db, ctx.workspace_id, ctx.revision_id)
        .await
        .map_err(|refusal| match refusal {
            OpenRefusal::Building(e) => workspace_fault("building the workspace", e),
            OpenRefusal::Revision { actual } => revision_refusal(actual, ctx.revision_id).into(),
            OpenRefusal::Scan(e) => workspace_fault("resolving the semantic model", e),
        })?;
    // `ScanDir`: the compiled model in memory or a directory on disk (#3833).
    let scan_dir = scan.scan.clone();
    let layer = tokio::task::spawn_blocking(move || {
        LayerSource::from_parts(scan_dir.directory(), scan_dir.compiled_yaml()).load_layer()
    })
    .await
    .map_err(|e| workspace_fault("loading the semantic model", e))?
    .map_err(|e| workspace_fault("loading the semantic model", format!("{e:?}")))?;
    let databases = scan.databases;
    let source_revision = scan.source_revision;
    drop(scan.scan); // the layer is parsed; nothing reads the scan directory again

    // Keyed by the revision the scan actually read, so the entry is immutable
    // content: no file write can make it stale, and a promote starts a new key.
    let engines = SemanticEngineCacheCtx {
        cache: ENGINE_CACHE.clone(),
        workspace_id: ctx.workspace_id,
    };
    let engine = engines
        .get_or_build(
            engines.scan_key(source_revision, &databases),
            Arc::new(layer.clone()),
            databases.clone(),
        )
        .await
        .map_err(|e| workspace_fault("building the semantic engine", e))?;
    let executor = ports.executors.engine_executor_factory(
        source,
        ctx.requested_by,
        WorkspaceRole::Viewer,
        Default::default(),
    );
    Ok(Opened {
        layer,
        engine,
        databases,
        executor,
    })
}
