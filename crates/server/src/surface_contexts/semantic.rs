//! `oxy-api-semantic`'s port ([`oxy_api_semantic::ports::SemanticRuntime`])
//! over the workspace runtime: the rollup short-circuit
//! (`preagg_context`), and the pre-aggregation cycle's workspace, an
//! `OxyProjectContext` with the cycle's [`CycleWorkspace`] over it
//! (`PreaggViews`, here since domain S3-3, from `oxy-api-semantic`'s
//! `preagg_executor`).
//!
//! Standalone (it names no sibling module), so a test can `#[path]`-include
//! it to build a semantic state over the real port.

use std::sync::Arc;

use agentic_connector::rollup::RollupSource;
use async_trait::async_trait;
use oxy_airlayer_compat::query::compile::{PreaggContext, PreaggSource};
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_airlayer_compat::{LoadLayer, layer_source::LayerSource};
use oxy_api_semantic::ports::{CycleWorkspaceOpened, RefreshKeyCacheHandle, SemanticRuntime};
use oxy_config_loader::adapters::workspace::background::build_workspace_manager;
use oxy_preagg::cycle::{CycleHost, CycleWorkspace};
use oxy_workspace_runtime::preagg_context;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// [`SemanticRuntime`] over the workspace runtime.
pub struct SemanticRuntimeAdapter {
    host: RuntimeHost,
}

impl SemanticRuntimeAdapter {
    /// The port over the runtime host a pre-aggregation cycle's context is
    /// built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn SemanticRuntime> {
        Arc::new(Self { host })
    }
}

#[async_trait]
impl SemanticRuntime for SemanticRuntimeAdapter {
    fn preagg_context(
        &self,
        workspace_id: Uuid,
        cache: Option<RefreshKeyCacheHandle>,
        renewal_threshold_secs: Option<u64>,
        freshness: RollupFreshness,
    ) -> Option<PreaggContext> {
        preagg_context::preagg_context(workspace_id, cache, renewal_threshold_secs, freshness)
    }

    fn rollup_source<'a>(&self, source: &'a PreaggSource) -> RollupSource<'a> {
        preagg_context::rollup_source(source)
    }

    fn blob_reads_available(&self) -> bool {
        preagg_context::blob_config().is_some()
    }

    async fn open_cycle(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<CycleWorkspaceOpened, String> {
        let workspace_manager =
            build_workspace_manager(db, workspace_id, self.host.revisions()).await?;
        let pre_aggregations = workspace_manager
            .config_manager
            .get_config()
            .pre_aggregations
            .clone();
        let renewal_threshold =
            oxy_config::preagg_check::resolve_renewal_threshold(pre_aggregations.as_ref());
        // Its own directory databases: every rollup rebuild writes first.
        let ctx = Arc::new(
            OxyProjectContext::new(workspace_manager, &self.host)
                .with_preagg_renewal_threshold_secs(renewal_threshold.as_secs())
                .with_own_directory_databases(),
        );
        Ok(CycleWorkspaceOpened {
            host: CycleHost {
                ctx: ctx.clone(),
                views: Arc::new(PreaggViews(ctx)),
            },
            pre_aggregations,
        })
    }
}

/// The cycle's views and configured databases, read off the same
/// `OxyProjectContext` the cycle takes as its `ConnectorProvider`.
struct PreaggViews(Arc<OxyProjectContext>);

#[async_trait]
impl CycleWorkspace for PreaggViews {
    fn is_database_configured(&self, name: &str) -> bool {
        OxyProjectContext::is_database_configured(&self.0, name)
    }

    fn is_airhouse_database(&self, name: &str) -> bool {
        use oxy_config::model::DatabaseType;
        self.0
            .workspace_manager()
            .resolve_database(name)
            .is_ok_and(|db| {
                matches!(
                    db.database_type,
                    DatabaseType::Airhouse(_) | DatabaseType::AirhouseManaged(_)
                )
            })
    }

    /// Load every declared view, fleet-safe: the compile boundary first (works on
    /// any node, including one with no working copy — a `serve`/`worker`-only node
    /// draining this Custom task), the workspace's FS second (works only when this
    /// node happens to have it checked out). Mirrors
    /// `scan_source::resolve_query_scan_source` + the same loader
    /// (`LayerSource::from_parts(..).load_layer()`) every other semantic-model
    /// surface in this crate already resolves through — replaces this module's old
    /// direct `**/*.view.yml` FS glob, which only ever worked on the ide node and
    /// is exactly the limitation this rewrite exists to lift.
    async fn load_views(
        &self,
        database_override: Option<&str>,
    ) -> Result<Vec<(oxy_airlayer_compat::View, String)>, String> {
        let scan = oxy_workspace_runtime::scan_source::resolve_query_scan_source(
            self.0.workspace_manager(),
            self.0.runtime_host().compile(),
        )
        .await
        .map_err(|e| e.message())?;
        let scan = scan.scan.clone();
        let layer = tokio::task::spawn_blocking(move || {
            LayerSource::from_parts(scan.directory(), scan.compiled_yaml()).load_layer()
        })
        .await
        .map_err(|e| format!("load_views task panicked: {e}"))?
        .map_err(|e| format!("failed to load semantic model: {e}"))?;

        Ok(layer
            .views
            .into_iter()
            .map(|view| {
                let db = database_override
                    .map(|s| s.to_string())
                    .or_else(|| view.datasource.clone())
                    .unwrap_or_else(|| "default".to_string());
                (view, db)
            })
            .collect())
    }
}
