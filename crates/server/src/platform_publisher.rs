//! The workspace runtime's [`PlatformPublisher`] port (depth E6, 5/5): the one
//! place a request's `OxyProjectContext` becomes the facade's
//! `Arc<dyn PlatformContext>`, the request extension every agentic handler
//! extracts. The workspace runtime builds the context and no longer names the
//! facade, so the coercion is done here, in the composition root.
//!
//! Self-contained on purpose (it names only `agentic-pipeline` and the
//! workspace runtime): the integration groups that mount `workspace_middleware`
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
}

impl PipelinePlatformPublisher {
    /// The port as the workspace middleware's state holds it.
    pub fn shared() -> Arc<dyn PlatformPublisher> {
        Arc::new(Self)
    }
}
