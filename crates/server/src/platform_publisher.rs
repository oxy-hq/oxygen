//! The workspace runtime's [`PlatformPublisher`] port (depth E6, 5/5): the one
//! place a request's `OxyProjectContext` becomes the facade's
//! `Arc<dyn PlatformContext>`, the request extension every agentic handler
//! extracts. The workspace runtime builds the context and no longer names the
//! facade, so the coercion is done here, in the composition root.
//!
//! It also inserts the handlers' preagg cache extension
//! (`oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx`, depth E11), the other
//! request extension the runtime cannot name.
//!
//! Self-contained on purpose (it names only `agentic-pipeline`, `oxy-surface-core`
//! and the workspace runtime): the integration groups that mount `workspace_middleware`
//! `#[path]`-include this file, as they include `compile_dispatcher.rs`, so a
//! test router publishes exactly what production does.

use std::sync::Arc;

use agentic_pipeline::platform::PlatformContext;
use axum::http::Extensions;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::request::workspace_context::PlatformPublisher;

/// Inserts the context as `Arc<dyn PlatformContext>`.
pub struct PipelinePlatformPublisher;

impl PlatformPublisher for PipelinePlatformPublisher {
    fn publish(&self, ctx: Arc<OxyProjectContext>, extensions: &mut Extensions) {
        let platform: Arc<dyn PlatformContext> = ctx;
        extensions.insert(platform);
    }

    fn publish_preagg(
        &self,
        cache: Option<oxy_workspace_runtime::preagg_context::SharedRefreshKeyCache>,
        renewal_threshold_secs: Option<u64>,
        extensions: &mut Extensions,
    ) {
        extensions.insert(oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx {
            cache,
            renewal_threshold_secs,
        });
    }
}

impl PipelinePlatformPublisher {
    /// The port as the workspace middleware's state holds it.
    pub fn shared() -> Arc<dyn PlatformPublisher> {
        Arc::new(Self)
    }
}
