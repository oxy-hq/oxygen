//! The router state Slack's webhooks take (domain S1): the node's semantic
//! caches, for the Layer-1 pre-aggregation cache an agent run compiles its
//! semantic queries through, and the context port the run's context is built
//! through (domain S3-3). `oxy-server` builds it from its `AppState` at the mount
//! (`driver_seams`), and [`crate::public_routes`] applies it inside this crate.
//!
//! The webhooks are public and never pass through the workspace middleware, so
//! nothing else inserts a `PreaggCacheCtx` for them: this is where the cache
//! comes from.

use oxy_surface_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_surface_core::sub_states::SemanticCaches;

use crate::events::execution::SlackRunHost;

/// What `/slack/events` and `/slack/interactivity` read: the semantic caches
/// and the context port, built from `AppState` when the router is mounted.
#[derive(Clone)]
pub struct SlackWebhookState {
    pub caches: SemanticCaches,
    /// What a run's context is built through (domain S3-3; `oxy-server`'s
    /// adapter over the workspace runtime).
    pub contexts: std::sync::Arc<dyn crate::ports::SlackContexts>,
    /// The compile boundary's read port a run's workspace manager and the
    /// agent picker resolve their revision through (domain S2-f2b).
    pub revisions: std::sync::Arc<dyn oxy_compile::CompiledRevisions>,
    /// The opener a run's workspace and its charts dir are opened through
    /// (domain S7-3b(vi)).
    pub opener: std::sync::Arc<dyn oxy_config::workspace_source::WorkspaceOpener>,
}

impl SlackWebhookState {
    /// The host an agent run started by a webhook carries: the rollup cache,
    /// the context port, and the analytics driver port.
    pub fn run_host(
        &self,
        analytics: std::sync::Arc<dyn agentic_runtime::drivers::AnalyticsRuns>,
    ) -> SlackRunHost {
        SlackRunHost {
            preagg: PreaggCacheCtx {
                cache: self.caches.preagg_cache.clone(),
                renewal_threshold_secs: self.caches.preagg_renewal_threshold_secs,
            },
            contexts: self.contexts.clone(),
            analytics,
            revisions: self.revisions.clone(),
            opener: self.opener.clone(),
        }
    }
}
