//! What a Slack-started agent run builds its context through (domain S3-3,
//! DOMAIN-DESIGN §19.4): over the workspace source the run opened itself, so
//! nothing is reopened and the run reads the revision it resolved.
//!
//! A driven port this surface alone shapes. Its one production implementation
//! is `oxy-server`'s adapter over the workspace runtime
//! (`crates/server/src/surface_contexts/slack.rs`), so this crate never names
//! `oxy-workspace-runtime`.

use std::sync::Arc;

use agentic_runtime::platform::PlatformContext;
use oxy_config::workspace_source::{WorkingCopySource, WorkspaceSecretWrites};
use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use uuid::Uuid;

/// Builds a Slack run's platform context.
pub trait SlackContexts: Send + Sync {
    /// The context over `source` (and the secret writes of the same
    /// manager), reading rollups through `preagg` when the node has a cache,
    /// with `org_id` named so the org's runtime flags read for it.
    fn context(
        &self,
        source: Arc<dyn WorkingCopySource>,
        secret_writes: Arc<dyn WorkspaceSecretWrites>,
        preagg: &PreaggCacheCtx,
        org_id: Uuid,
    ) -> Arc<dyn PlatformContext>;
}
