//! The workspace's semantic side: its database configs for dialect mapping,
//! the semantic-engine cache, and the local-rollup (pre-aggregation)
//! short-circuit.
//!
//! One of the three pieces `agentic_automation::WorkspaceContext` is made of;
//! see `agentic_runtime::workspace_host` for the other two and why it is split.
//! Synchronous throughout.

use std::sync::{Arc, RwLock};

use crate::refresh_key_cache::RefreshKeyCache;

/// What a run needs from the workspace to compile semantic queries and to
/// serve them from a local rollup.
pub trait SemanticWorkspace: Send + Sync {
    /// Database configurations for dialect mapping.
    fn database_configs(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig>;

    /// Return the shared in-process refresh key cache, if the server has one configured.
    ///
    /// Returns `None` in contexts without a long-lived cache (e.g. CLI, tests).
    fn refresh_key_cache(&self) -> Option<Arc<RwLock<RefreshKeyCache>>> {
        None
    }

    /// Renewal threshold (seconds) used on the query read-path to decide
    /// whether a cached refresh-key is still fresh. Must match the worker's
    /// `pre_aggregations.refresh_worker.renewal_threshold`. Defaults to 120s.
    fn preagg_renewal_threshold_secs(&self) -> u64 {
        120
    }

    /// The workspace this context belongs to — the pre-aggregation cache key.
    /// `None` in contexts with no workspace row (CLI, tests), which disables
    /// the local-rollup short-circuit rather than guessing a key.
    fn preagg_workspace_id(&self) -> Option<uuid::Uuid> {
        None
    }

    /// This node's rollup cache: the manifest and the local Parquet probe the
    /// short-circuit reads through.
    ///
    /// **No default, on purpose.** A defaulted `None` would let a host that
    /// serves rollups forget this and quietly hand every query to the
    /// warehouse, with nothing failing. So every host states its answer: the
    /// adapter (`oxy_workspace_runtime::preagg_context::StateDirRollups`) where
    /// it serves rollups, `None` where it has no rollup tier by design (a
    /// preview, which reads a branch the rollups were not built from; a CLI or
    /// test host with no rebuild worker). `None` compiles every query to
    /// warehouse SQL.
    fn rollup_manifests(&self) -> Option<Arc<dyn crate::RollupManifests>>;

    /// Where to read a rollup this node did not build. `None` keeps single-node
    /// behavior: the local file is the only copy.
    fn preagg_blob(&self) -> Option<crate::BlobConfig> {
        None
    }

    /// Whether this context's queries must decline a stale rollup rather than
    /// serve it. `false` is the read-surface posture every automation and Data
    /// App task wants; see `PreaggContext::require_fresh` for who sets it.
    fn preagg_require_fresh(&self) -> bool {
        false
    }

    /// The shared semantic-engine cache and the workspace to key it by.
    ///
    /// `None` — the default — compiles every query against an engine built for
    /// that call, which re-reads the semantic directory and rebuilds the join
    /// graph each time. The real host adapter overrides it; test fakes and CLI
    /// contexts need no change.
    ///
    /// Deliberately NOT derived from [`Self::preagg_workspace_id`], though both
    /// name a workspace: a host that returns `None` there to disable the
    /// pre-aggregation short-circuit must not silently disable engine caching
    /// too. One override, one meaning.
    ///
    /// No revision is offered, on purpose. The rest of an engine's identity is
    /// the layer SOURCE, which only the caller knows — it depends on the path
    /// that caller scans, not on which revision the context is pinned to. See
    /// `oxy_airlayer_compat::engine_cache::LayerSource`; handing a pinned
    /// revision out here is how it would get used as a key again.
    fn semantic_engine_cache(
        &self,
    ) -> Option<(
        std::sync::Arc<oxy_airlayer_compat::SemanticEngineCache>,
        uuid::Uuid,
    )> {
        None
    }

    /// The assembled local-rollup short-circuit, or `None` to compile every
    /// query to warehouse SQL. Assembled here, from one set of accessors, so
    /// no caller has to remember which pieces belong together.
    fn preagg_context(&self) -> Option<crate::PreaggContext> {
        Some(crate::PreaggContext {
            workspace_id: self.preagg_workspace_id()?,
            cache: self.refresh_key_cache()?,
            manifests: self.rollup_manifests()?,
            renewal_threshold_secs: self.preagg_renewal_threshold_secs(),
            blob: self.preagg_blob(),
            require_fresh: self.preagg_require_fresh(),
        })
    }
}
