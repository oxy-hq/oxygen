//! The two per-workspace semantic caches `AppState` holds, and their
//! constructors. Both live in `oxy-airlayer-compat`, so they can share one
//! `LayerSource`, and are re-exported below under their old names.
//!
//! The generic `TtlCache<V>` they were once aliases of went to its one user,
//! `oxy_workspace_runtime::workspace_cache` (the `OxyProjectContext`-typed
//! `WorkspaceContextCache`), in depth E10.
//!
//! Staleness: TTL bounds how long a cached entry can lag a workspace's on-disk
//! config change. Explicit invalidation on every semantic file write is the
//! primary freshness mechanism; the TTL is a safety net.

use std::sync::Arc;

/// The parsed-layer cache is **not** a `TtlCache` alias any more either, and for
/// the reason its sibling moved: it is keyed on `(workspace_id, layer source)`,
/// and `LayerSource` is defined next to the engine cache in
/// `oxy-airlayer-compat`. Keeping the layer key here would mean a second name
/// for that concept in a second crate.
///
/// Keyed on `workspace_id` alone — as it was — the two scan roots of one
/// workspace collided: on an `ide` or `all` node the world-model handlers scan
/// the working copy while `/semantic`, metric-tree and preagg scan the compile
/// boundary, and whichever ran first decided what the other saw for a TTL. That
/// also undercut the engine cache one level up, which keys on the source
/// honestly but can only be as right as the layer it is handed. See
/// `oxy_airlayer_compat::layer_cache`.
pub use oxy_airlayer_compat::SemanticLayerCache;

pub fn new_semantic_layer_cache() -> Arc<SemanticLayerCache> {
    // 60s TTL: cheap safety net; explicit invalidation on every semantic file
    // write keeps the cache fresh within the same editing session.
    SemanticLayerCache::new()
}

/// The compiled-engine cache is **not** a `TtlCache` alias any more: it lives in
/// `oxy-airlayer-compat` so `agentic-semantic` and `agentic-analytics` can reach
/// the same instance. Importing it from here would be a cargo cycle — this crate
/// already depends on `agentic-semantic`.
///
/// Re-exported under the old name so the eight `AppState` construction sites and
/// the `server::router::workspace_cache` shim are unchanged.
///
/// Two differences from the type this replaced, both deliberate:
///   * it is keyed on `(workspace_id, layer source, dialects)`, not
///     `workspace_id` alone — where the source says whether the layer came from
///     this node's working copy or from a materialised compiled revision. See
///     `oxy_airlayer_compat::engine_cache`;
///   * it holds a bare `Arc<SemanticEngine>`. The old alias wrapped the engine in
///     a `Mutex` on the stated grounds that it is "`Send` but not `Sync`". It is
///     both, so the lock only serialised compiles that could have run in
///     parallel; `preagg_rebuild` (now `oxy_preagg::rebuild`) had already been sharing a bare
///     `Arc<SemanticEngine>` across spawned tasks, which is only possible for a
///     `Sync` type.
pub use oxy_airlayer_compat::SemanticEngineCache;

pub fn new_semantic_engine_cache() -> Arc<SemanticEngineCache> {
    // Explicit invalidation on every semantic file write is the primary freshness
    // mechanism (same as the layer cache). TTL is a safety net only, and it is
    // deliberately the layer cache's 60s rather than longer: an engine must not
    // outlive the layer it has to agree with. See `engine_cache`.
    SemanticEngineCache::new()
}
