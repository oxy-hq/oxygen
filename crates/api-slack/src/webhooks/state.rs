//! The router state Slack's webhooks take (domain S1): the node's semantic
//! caches, for the Layer-1 pre-aggregation cache an agent run compiles its
//! semantic queries through, and the runtime ports the run's host is built
//! from. `oxy-server` builds it from its `AppState` at the mount
//! (`driver_seams`), and [`crate::public_routes`] applies it inside this crate.
//!
//! The webhooks are public and never pass through the workspace middleware, so
//! nothing else inserts a `PreaggCacheCtx` for them: this is where the cache
//! comes from.

use oxy_app_core::preagg_cache_ctx::PreaggCacheCtx;
use oxy_app_core::sub_states::{RuntimePorts, SemanticCaches};

use crate::events::execution::SlackRunHost;

/// What `/slack/events` and `/slack/interactivity` read: the semantic caches
/// and the runtime ports, copied out of `AppState` when the router is mounted.
#[derive(Clone)]
pub struct SlackWebhookState {
    pub caches: SemanticCaches,
    pub runtime: RuntimePorts,
}

impl SlackWebhookState {
    /// The host an agent run started by a webhook carries: the rollup cache,
    /// the runtime host over these ports (with the deployment's Airhouse pool
    /// ceiling), and the analytics driver port.
    pub fn run_host(
        &self,
        analytics: std::sync::Arc<dyn agentic_runtime::drivers::AnalyticsRuns>,
    ) -> SlackRunHost {
        let ports = &self.runtime;
        SlackRunHost {
            preagg: PreaggCacheCtx {
                cache: self.caches.preagg_cache.clone(),
                renewal_threshold_secs: self.caches.preagg_renewal_threshold_secs,
            },
            host: oxy_workspace_runtime::runtime_host::RuntimeHost::new(
                oxy_workspace_runtime::runtime_host::RuntimeHostParts {
                    compile: ports.compile_host.clone(),
                    dispatcher: ports.compile_dispatcher.clone(),
                    monitoring: ports.monitoring.clone(),
                    revisions: ports.compiled_revisions.clone(),
                    pool_ceiling: oxy_app_core::config::BootConfig::current()
                        .airhouse_pool
                        .ceiling(),
                    workspace_opener: ports.workspace_opener.clone(),
                    local_duckdb: ports.local_duckdb,
                    feature_flags: ports.feature_flags,
                    metric_usage: ports.metric_usage,
                },
            ),
            analytics,
        }
    }
}
