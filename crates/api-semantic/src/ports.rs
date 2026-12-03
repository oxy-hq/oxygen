//! What this surface reads the workspace runtime through (domain S3-3,
//! DOMAIN-DESIGN §19.4/§19.5), so it never names `oxy-workspace-runtime`:
//!
//! - the SQL execute, through the shared workspace SQL port
//!   ([`WorkspaceSql`], `oxy-workspace-request`);
//! - the semantic scan, through the shared metric-executor port
//!   ([`WorkspaceMetricExecutors::resolve_scan`]);
//! - the rollup short-circuit and the pre-aggregation cycle's workspace,
//!   through this surface's own [`SemanticRuntime`].
//!
//! Each has one production implementation in `oxy-server`
//! (`crates/server/src/workspace_sql.rs`,
//! `crates/server/src/workspace_metric_executors.rs` and
//! `crates/server/src/surface_contexts/semantic.rs`).

use std::sync::Arc;

use agentic_connector::rollup::RollupSource;
use async_trait::async_trait;
use oxy_airlayer_compat::query::compile::{PreaggContext, PreaggSource};
use oxy_airlayer_compat::query::rollup_freshness::RollupFreshness;
use oxy_config::model::PreaggConfig;
use oxy_preagg::cycle::CycleHost;
use oxy_workspace_request::{WorkspaceMetricExecutors, WorkspaceSql};
use sea_orm::DatabaseConnection;
use uuid::Uuid;

/// The node's Layer-1 refresh-key cache, as the workspace middleware hands it
/// a handler (`PreaggCacheCtx::cache`).
pub type RefreshKeyCacheHandle =
    Arc<std::sync::RwLock<oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache>>;

/// One workspace opened for a pre-aggregation cycle: what the cycle connects
/// and reads its views through, and the workspace's `pre_aggregations:` block
/// the cycle's settings come from.
pub struct CycleWorkspaceOpened {
    pub host: CycleHost,
    pub pre_aggregations: Option<PreaggConfig>,
}

/// The rollup side of the semantic surface.
#[async_trait]
pub trait SemanticRuntime: Send + Sync {
    /// The rollup short-circuit for one request, or `None` when the node has
    /// no Layer-1 cache or the request runs under a staging pin.
    fn preagg_context(
        &self,
        workspace_id: Uuid,
        cache: Option<RefreshKeyCacheHandle>,
        renewal_threshold_secs: Option<u64>,
        freshness: RollupFreshness,
    ) -> Option<PreaggContext>;

    /// `source` as the rollup engine reads it.
    fn rollup_source<'a>(&self, source: &'a PreaggSource) -> RollupSource<'a>;

    /// Whether this process can read a rollup another node built (a blob
    /// bucket is configured).
    fn blob_reads_available(&self) -> bool;

    /// `workspace_id`'s context for one pre-aggregation cycle: its own
    /// directory databases (a rebuild writes first), and the renewal
    /// threshold its `pre_aggregations:` block sets.
    async fn open_cycle(
        &self,
        db: &DatabaseConnection,
        workspace_id: Uuid,
    ) -> Result<CycleWorkspaceOpened, String>;
}

/// The three ports, carried together in router state.
#[derive(Clone)]
pub struct SemanticPorts {
    pub sql: Arc<dyn WorkspaceSql>,
    pub executors: Arc<dyn WorkspaceMetricExecutors>,
    pub runtime: Arc<dyn SemanticRuntime>,
}
