//! `oxy-api-world-model`'s port
//! ([`oxy_api_world_model::ports::CustomAppBoundaries`]) over the workspace
//! runtime's `semantic_boundary`: the gated caller's project context and scan,
//! the layer load, and the project-scoped result cache the metric-tree twins
//! in `oxy-api-custom-apps` share.
//!
//! The caller it opens for is the gate's answer (`app.gated()`), which the
//! surface's `enter_semantic_boundary` takes only after
//! `check_custom_app_gates` ran: a `GatedCaller` has one constructor, the
//! gate's.
//!
//! Standalone (it names no sibling module), because the world-model tests
//! `#[path]`-include it to build a surface state over the real port.

use std::sync::Arc;

use axum::response::Response;
use oxy_api_world_model::ports::{CustomAppBoundaries, CustomAppBoundary, GatedCaller};
use oxy_config::scan_dir::ScanDir;
use oxy_config::workspace_source::WorkingCopySource;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use oxy_workspace_runtime::semantic_boundary::{self, SemanticBoundary, open_semantic_boundary};

/// [`CustomAppBoundaries`] over `semantic_boundary`.
pub struct CustomAppBoundariesAdapter {
    host: RuntimeHost,
}

impl CustomAppBoundariesAdapter {
    /// The port over the runtime host the boundary's context is built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn CustomAppBoundaries> {
        Arc::new(Self { host })
    }
}

/// One opened boundary.
struct Opened(SemanticBoundary);

impl CustomAppBoundary for Opened {
    fn source(&self) -> Arc<dyn WorkingCopySource> {
        self.0.proj_ctx.workspace_source()
    }

    fn scan(&self) -> ScanDir {
        self.0.scan.clone()
    }

    fn cache_lookup(&self, ns: &'static str, key: &str, refresh: bool) -> Option<Response> {
        semantic_boundary::cache_lookup(&self.0, ns, key, refresh)
    }

    fn cache_store(&self, ns: &'static str, key: &str, body: Vec<u8>) -> Response {
        semantic_boundary::cache_store_bytes(&self.0, ns, key, body)
    }
}

#[async_trait::async_trait]
impl CustomAppBoundaries for CustomAppBoundariesAdapter {
    async fn open(&self, caller: GatedCaller<'_>) -> Result<Box<dyn CustomAppBoundary>, Response> {
        let boundary = open_semantic_boundary(caller, &self.host).await?;
        Ok(Box::new(Opened(boundary)))
    }

    async fn load_layer(
        &self,
        scan: ScanDir,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, Response> {
        semantic_boundary::load_layer(scan).await
    }
}
