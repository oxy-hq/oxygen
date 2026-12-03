//! What this surface reads the workspace runtime through (domain S3-3,
//! DOMAIN-DESIGN §19.4/§19.5), so it never names `oxy-workspace-runtime`:
//!
//! - the warehouse, through the shared workspace SQL port
//!   ([`oxy_workspace_request::WorkspaceSql`]);
//! - the semantic scan and the query executors, through the shared
//!   metric-executor port ([`oxy_workspace_request::WorkspaceMetricExecutors`]);
//! - the custom-app twins' semantic boundary (the gated caller's context, its
//!   scan, the layer load and the result cache), through this surface's own
//!   [`CustomAppBoundaries`].
//!
//! Each has one production implementation in `oxy-server`
//! (`crates/server/src/workspace_sql.rs`,
//! `crates/server/src/workspace_metric_executors.rs` and
//! `crates/server/src/surface_contexts/world_model.rs`).

use std::sync::Arc;

use async_trait::async_trait;
use axum::response::Response;
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkingCopySource;
/// The gate's admitted caller, at the workspace row (`app.gated()`).
pub type GatedCaller<'a> = oxy_shared::gated_caller::GatedCaller<'a, entity::workspaces::Model>;

/// One custom-app request's semantic boundary: the caller the gate admitted,
/// the workspace their context reads, and the scan it resolved.
pub trait CustomAppBoundary: Send + Sync {
    /// The workspace the context reads, config face and run face alike.
    fn source(&self) -> Arc<dyn WorkingCopySource>;

    /// The scan the boundary resolved: the compiled revision's files on a
    /// serve replica, the working copy's directory where one is held.
    fn scan(&self) -> ScanDir;

    /// The cached JSON answer for `(ns, key)` in this request's partition
    /// (its project, and its staging pin when it has one), unless `refresh`.
    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response>;

    /// Store `body` (serialized JSON) under `(ns, key)` in this request's
    /// partition, and answer with it.
    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response;
}

/// Opens the semantic boundary of a custom-app request the gate admitted.
#[async_trait]
pub trait CustomAppBoundaries: Send + Sync {
    /// The project context for `caller` and its scan, compile boundary first;
    /// on a stateless replica with nothing compiled, the
    /// `503 + X-Oxy-Needs-Recompile` response (a compile has been asked for).
    async fn open(&self, caller: GatedCaller<'_>) -> Result<Box<dyn CustomAppBoundary>, Response>;

    /// Parse the semantic model from `scan` on the blocking pool, under the
    /// request's Sentry hub; the refusal is the response.
    async fn load_layer(
        &self,
        scan: ScanDir,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, Response>;
}
