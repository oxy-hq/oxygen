//! The semantic caches a workspace handler takes: the per-workspace layer and
//! engine caches the workspace middleware (and oxy-server's local-mode context)
//! leave on a request.
//!
//! Down from `oxy_workspace_runtime::request::workspace_context` in domain S3
//! (decision B). The writers leave the caches through the kernel's
//! `oxy_airlayer_compat::request_caches`, whose key is private; these
//! extractors are its one reader, so a writer and a reader cannot disagree on
//! the key. Absent caches answer 500, as before.

use std::future::Future;

use axum::extract::FromRequestParts;
use axum::http::StatusCode;
use axum::http::request::Parts;
use oxy_airlayer_compat::{LoadLayer, layer_source::LayerSource};
use uuid::Uuid;

/// Per-workspace airlayer SemanticLayer cache. Left by workspace_middleware
/// so handlers avoid re-parsing all `.view.yml`/`.topic.yml` files on every
/// request. Call `get_or_load` for a cached layer, `invalidate` after writes.
#[derive(Clone)]
pub struct SemanticLayerCacheCtx {
    pub cache: std::sync::Arc<oxy_airlayer_compat::SemanticLayerCache>,
    pub workspace_id: Uuid,
    /// The engine cache, so a layer reload can drop the engines built from the
    /// layer it replaced.
    ///
    /// The two are not independent: the world-model handlers PLAN from the
    /// layer and COMPILE against the engine, so an engine that outlives its
    /// layer compiles a plan referencing members it has never seen — and those
    /// handlers map compile failures to `None`, which renders an empty panel
    /// rather than an error. Holding the handle here is what lets one reload
    /// speak for both.
    pub engine_cache: std::sync::Arc<oxy_airlayer_compat::SemanticEngineCache>,
}

impl SemanticLayerCacheCtx {
    /// Returns a cached `Arc<oxy_airlayer_compat::SemanticLayer>`, loading from
    /// disk on the first call per (workspace, source) (or after `invalidate`).
    /// The load is offloaded to a blocking thread so it does not stall the Tokio
    /// worker pool.
    ///
    /// `source_revision` is the revision the scan actually READ — `None` for the
    /// working copy — the same `Option<Uuid>` the engine cache takes, so one
    /// value describes the layer and the engine built from it. It is NOT
    /// `config_manager.revision_id()`, which reports the pin and is `Some` even
    /// on a node serving its own working copy; get it from
    /// `QueryScanSource::source_revision()`, or pass `None` at a handler that
    /// scans `semantics_scan_path()` unconditionally.
    pub async fn get_or_load(
        &self,
        source_revision: Option<Uuid>,
        scan: oxy_config::scan_dir::ScanDir,
    ) -> Result<
        std::sync::Arc<oxy_airlayer_compat::SemanticLayer>,
        oxy_airlayer_compat::SemanticError,
    > {
        let key = oxy_airlayer_compat::LayerKey::for_source(self.workspace_id, source_revision);
        if let Some(layer) = self.cache.lookup(&key) {
            tracing::debug!(workspace_id = %self.workspace_id, source = ?key.source, "semantic model cache hit");
            return Ok(layer);
        }
        tracing::info!(workspace_id = %self.workspace_id, source = ?key.source, directory = ?scan.directory(), "semantic model cache miss — loading");
        let t0 = std::time::Instant::now();
        let layer = tokio::task::spawn_blocking(move || {
            LayerSource::from_parts(scan.directory(), scan.compiled_yaml()).load_layer()
        })
        .await
        .map_err(|e| {
            oxy_airlayer_compat::SemanticError::Engine(format!("blocking task failed: {e}"))
        })??;
        tracing::info!(workspace_id = %self.workspace_id, source = ?key.source, elapsed_ms = t0.elapsed().as_millis(), "semantic model loaded");
        let arc_layer = std::sync::Arc::new(layer);
        self.cache.insert(key, arc_layer.clone());
        // This layer is new to the process, so every cached engine for THIS
        // SOURCE was built from the one it replaces. Dropping them here is what
        // keeps "plan from the layer, compile against the engine" honest: an
        // edit that lands out of band (the Builder Agent writes files without
        // going through `POST /files`) is otherwise invisible to the engine
        // until its own TTL lapses, and the world-model handlers report the
        // resulting compile failure as an empty panel.
        //
        // Scoped to `key.source`, not the workspace. Since the layer cache
        // gained the source in its own key, a working-copy reload no longer
        // replaces the layer a `Revision(R)` engine was built from — so a
        // workspace-wide flush here would evict live engines for no reason,
        // and would move the promote-window ping-pong `engine_cache` avoids on
        // insert onto the layer/engine edge instead. The out-of-band edit this
        // guards against is a working-copy edit, so a working-copy reload
        // retiring working-copy engines is the whole requirement.
        self.engine_cache
            .invalidate_source(self.workspace_id, key.source);
        Ok(arc_layer)
    }

    /// Evicts every source's layer for this workspace so the next `get_or_load`
    /// reloads from disk. The callers — a semantic file write, a branch switch,
    /// a pull — mutate the working copy, but they know only that the workspace
    /// changed, not which of its keys that invalidates.
    pub fn invalidate(&self) {
        self.cache.invalidate_workspace(self.workspace_id);
    }
}

impl<S> FromRequestParts<S> for SemanticLayerCacheCtx
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = oxy_airlayer_compat::request_caches::get(&parts.extensions)
            .map(|caches| SemanticLayerCacheCtx {
                cache: caches.layers,
                workspace_id: caches.workspace_id,
                engine_cache: caches.engines,
            })
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR);
        async move { result }
    }
}

/// Cached compiled `SemanticEngine` for a workspace, injected by workspace middleware.
///
/// This is the request-scoped handle on the process-wide cache in
/// `oxy_airlayer_compat::engine_cache`.
///
/// It deliberately does NOT carry the request's pinned revision. An engine is
/// identified by the layer source the caller actually read, and the pin cannot
/// tell you that: a node holding a working copy is `Origin::Compiled` too, so
/// `ConfigManager::revision_id()` is `Some` for a working-copy reader as much
/// as for a revision reader. Callers pick [`Self::working_copy_key`] or
/// [`Self::scan_key`] according to what they read.
#[derive(Clone)]
pub struct SemanticEngineCacheCtx {
    pub cache: std::sync::Arc<oxy_airlayer_compat::SemanticEngineCache>,
    pub workspace_id: Uuid,
}

impl SemanticEngineCacheCtx {
    /// Key for an engine built from this node's WORKING COPY.
    ///
    /// For handlers reading `config_manager.semantics_scan_path()`.
    ///
    /// The pinned revision is deliberately not consulted: it is `Some` on a
    /// node serving its own working copy, so keying by it would let a
    /// working-copy read and a revision read share one engine.
    pub fn working_copy_key(
        &self,
        databases: &[oxy_airlayer_compat::DatabaseConfig],
    ) -> oxy_airlayer_compat::EngineKey {
        oxy_airlayer_compat::EngineKey::working_copy(self.workspace_id, databases)
    }

    /// Key for a caller that resolved its scan through `oxy_config_loader::config::scan`.
    ///
    /// `source_revision` is what that scan actually read — `Some` only when it
    /// materialised the compiled revision. Get it from
    /// `oxy_workspace_runtime::scan_source::QueryScanSource::source_revision`,
    /// never from `ConfigManager::revision_id()`.
    pub fn scan_key(
        &self,
        source_revision: Option<Uuid>,
        databases: &[oxy_airlayer_compat::DatabaseConfig],
    ) -> oxy_airlayer_compat::EngineKey {
        oxy_airlayer_compat::EngineKey::for_source(self.workspace_id, source_revision, databases)
    }

    /// Returns a cached engine, building it from `layer` + `databases` on the
    /// first call.
    ///
    /// The build runs on the blocking pool — it revalidates the layer and
    /// rebuilds the join graph. The engine is `Send + Sync`, so what comes back
    /// is a bare `Arc` that callers may compile against concurrently and hold
    /// across awaits; there is no guard to drop.
    pub async fn get_or_build(
        &self,
        key: oxy_airlayer_compat::EngineKey,
        layer: std::sync::Arc<oxy_airlayer_compat::SemanticLayer>,
        databases: Vec<oxy_airlayer_compat::DatabaseConfig>,
    ) -> Result<
        std::sync::Arc<oxy_airlayer_compat::SemanticEngine>,
        oxy_airlayer_compat::SemanticError,
    > {
        let workspace_id = self.workspace_id;
        let source = key.source;
        // Fast path: a hit costs one lock and no blocking-pool hop.
        if let Some(engine) = self.cache.lookup(&key) {
            return Ok(engine);
        }
        let cache = self.cache.clone();
        tracing::info!(%workspace_id, ?source, "semantic engine cache miss — building engine");
        let t0 = std::time::Instant::now();
        let result = tokio::task::spawn_blocking(move || {
            cache.get_or_build(key, || {
                oxy_airlayer_compat::build_engine((*layer).clone(), &databases)
            })
        })
        .await;
        // The error is RETURNED, not just logged. It is the airlayer validation
        // message for the workspace's own `.view.yml` — the one thing that tells
        // the person looking at an empty IDE panel what to fix — and a
        // handler-level "engine unavailable" throws it away.
        match result {
            Ok(Ok(engine)) => {
                tracing::info!(%workspace_id, ?source, elapsed_ms = t0.elapsed().as_millis(), "semantic engine built and cached");
                Ok(engine)
            }
            Ok(Err(e)) => {
                tracing::warn!(%workspace_id, ?source, error = %e, elapsed_ms = t0.elapsed().as_millis(), "semantic engine build failed");
                Err(e)
            }
            Err(e) => {
                tracing::warn!(%workspace_id, ?source, error = %e, "semantic engine build task failed");
                Err(oxy_airlayer_compat::SemanticError::Engine(format!(
                    "engine build task failed: {e}"
                )))
            }
        }
    }

    /// Evicts every cached engine for this workspace — all revisions, all
    /// dialect maps (call alongside `SemanticLayerCacheCtx::invalidate`).
    pub fn invalidate(&self) {
        self.cache.invalidate_workspace(self.workspace_id);
    }
}

impl<S> FromRequestParts<S> for SemanticEngineCacheCtx
where
    S: Send + Sync,
{
    type Rejection = StatusCode;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let result = oxy_airlayer_compat::request_caches::get(&parts.extensions)
            .map(|caches| SemanticEngineCacheCtx {
                cache: caches.engines,
                workspace_id: caches.workspace_id,
            })
            .ok_or(StatusCode::INTERNAL_SERVER_ERROR);
        async move { result }
    }
}
