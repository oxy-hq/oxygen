//! `oxy-api-slack`'s port ([`oxy_api_slack::ports::SlackContexts`]) over the
//! workspace runtime's `OxyProjectContext`, built over the source the run
//! opened.
//!
//! Standalone (it names no sibling module), because the Slack tests
//! `#[path]`-include it to build a run host over the real port.

use std::sync::Arc;

use agentic_runtime::platform::PlatformContext;
use oxy_api_slack::ports::SlackContexts;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::runtime_host::RuntimeHost;
use uuid::Uuid;

/// [`SlackContexts`] over `OxyProjectContext::from_parts`.
pub struct SlackContextsAdapter {
    host: RuntimeHost,
}

impl SlackContextsAdapter {
    /// The port over the runtime host a Slack run's context is built with.
    pub fn port(host: RuntimeHost) -> Arc<dyn SlackContexts> {
        Arc::new(Self { host })
    }
}

impl SlackContexts for SlackContextsAdapter {
    fn context(
        &self,
        source: Arc<dyn WorkingCopySource>,
        secret_writes: Arc<dyn WorkspaceSecretWrites>,
        preagg: &PreaggCacheCtx,
        org_id: Uuid,
    ) -> Arc<dyn PlatformContext> {
        Arc::new(
            OxyProjectContext::from_parts(source, secret_writes, &self.host)
                .with_preagg(&preagg.parts())
                .with_org(org_id),
        )
    }
}
