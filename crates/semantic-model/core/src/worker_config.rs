//! The bag one `preagg_cycle` task threads through the runtime.

use std::sync::Arc;

use uuid::Uuid;

use crate::blob::PreaggBlobStore;
use crate::warehouse::RollupParquetWriter;

/// The bag `cycle::run_preagg_task`/`RebuildContext` need, built fresh per task from
/// the payload's `workspace_id` by `oxy-api-semantic`'s `preagg_executor`
/// (`build_task_config`).
pub struct PreaggWorkerConfig {
    pub renewal_threshold: std::time::Duration,
    /// The pre-aggregation cache key. Not the workspace PATH, which the
    /// reader side resolves per-branch — see `state_dir::airlayer_cache_key`.
    pub workspace_id: Uuid,
    pub schema: String,
    pub database: Option<String>,
    pub manifest_write_lock: Arc<tokio::sync::Mutex<()>>,
    /// The shared object store the cache is mirrored to, for the other nodes
    /// ([`crate::blob`]). `oxy-api-semantic`'s `CompilePreaggBlobStore` in
    /// production.
    pub blob: Arc<dyn PreaggBlobStore>,
    /// What writes a pulled rollup's Parquet ([`crate::warehouse`]).
    /// `oxy-api-semantic`'s `DuckDbRollupParquet` in production.
    pub parquet: Arc<dyn RollupParquetWriter>,
    /// Whether the cycle sweeps leftover rollup tables
    /// (`crate::leftover_tables`). Off unless the deployment opts in with
    /// `OXY_PREAGG_LEFTOVER_SWEEP` (`oxy_surface_core::config::BootConfig`).
    pub leftover_sweep: bool,
    /// The DuckLake catalog an Airhouse tenant's tables are in, which the
    /// sweep lists from. Named by the deployment (`AIRHOUSE_CATALOG`, default
    /// `lake`), never asked of the session: over Airhouse's wire
    /// `current_database()` need not be that catalog.
    pub ducklake_catalog: String,
}
