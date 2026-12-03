//! [`PreaggContext`] and [`BlobConfig`]: what the rollup short-circuit needs
//! to find a rollup. Out of `oxy_airlayer_compat::query::compile` in domain R5, with the
//! rest of the workspace's semantic contract, so the platform handle in
//! `agentic-runtime` can name it; `agentic-semantic` re-exports both.

use std::sync::{Arc, RwLock};

use super::RollupManifests;
use super::refresh_key_cache::RefreshKeyCache;

/// What a DuckDB connection needs to read this workspace's rollups from the
/// blob store: the bucket, and the endpoint details `httpfs` wants.
///
/// Credentials are deliberately absent — the connection uses the pod's own
/// credential chain (see `agentic_connector::rollup`), so nothing secret travels
/// through the compile path.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BlobConfig {
    pub bucket: String,
    pub region: Option<String>,
    pub endpoint_url: Option<String>,
}

/// Everything the rollup short-circuit needs, in one value.
///
/// Bundled rather than passed as four positional arguments because they are
/// one decision — "may this query be served from a rollup, and how do I find
/// one?" — and because the pieces were previously easy to mismatch: the cache
/// key in particular used to be a *path*, which a caller with a materialised
/// scan path in scope could (and did) supply by mistake.
#[derive(Clone)]
pub struct PreaggContext {
    /// The cache key. Not a path: the request path resolves `?branch=` to a
    /// `.worktrees/<branch>` checkout while the rebuild cycle runs against the
    /// default-branch root, so a path-derived key sent reader and writer to
    /// two different directories and every rollup read as uncached on a
    /// feature branch.
    pub workspace_id: uuid::Uuid,
    /// Layer-1 in-process refresh-key cache, shared with the rebuild worker.
    pub cache: Arc<RwLock<RefreshKeyCache>>,
    /// This node's rollup cache: the manifest and the local Parquet probe.
    /// Required: a context with a rollup tier always has somewhere to read
    /// it from, and a manifest it cannot find means the warehouse.
    pub manifests: Arc<dyn RollupManifests>,
    pub renewal_threshold_secs: u64,
    /// Where to read a rollup this node did not build. `None` → local disk
    /// only, which is correct for a single-node deployment and for any
    /// deployment with no blob bucket configured.
    pub blob: Option<BlobConfig>,
    /// Decline a rollup `oxy_airlayer_compat::query::compile::check_and_seed_freshness` does not call fresh,
    /// instead of serving it while the rebuild catches up.
    ///
    /// **Know what the gate measures.** It is a *cold-cache* guard, not a lag
    /// detector: "fresh" means this rollup's refresh key was checked within
    /// `renewal_threshold_secs` and still matches the manifest's value. It
    /// cannot see how far behind the rollup's own `preagg_cycle` is — a cache
    /// hit seeded from that same manifest agrees with it by construction. So
    /// `true` declines on a cold or expired entry (including the first look of
    /// any process, which seeds it) and on a manifest the rebuild has moved
    /// under a live entry; it does not decline a rollup that is uniformly and
    /// quietly behind. Widening it to real lag means comparing the manifest's
    /// `build_date` against the rollup's refresh interval, which this context
    /// does not carry.
    ///
    /// `false` — the read-surface posture — is right for a chart or a chat
    /// answer: a rollup a few minutes behind beats a warehouse scan, the
    /// **Pre-aggregated** badge says where the number came from, and the
    /// seeding this check does is what triggers the rebuild.
    ///
    /// `true` is for the surfaces that turn a number into an *assertion about
    /// the data* rather than a display of it — the anomaly scan and its
    /// explain. A rollup whose newest buckets are missing or partial reads as
    /// a drop, `persist_scan` writes that to the Insights Inbox, and an
    /// unhealthy transition pages Slack. `.monitor.yml`'s `freshness` horizon
    /// guards *warehouse* lag and knows nothing about rollup lag, so the cheap
    /// guard is worth having — it costs those paths a warehouse scan on the
    /// ticks where the cache cannot vouch for the rollup at all.
    pub require_fresh: bool,
}
