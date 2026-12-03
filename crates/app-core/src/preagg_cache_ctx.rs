//! The Layer-1 preagg cache a request carries, for handlers that compile a
//! semantic query through the same preagg-aware path the background worker uses.
//! The workspace middleware attaches it; the custom-app serve route takes it
//! as required router state (`oxy_api_custom_apps::serve::ServeState`) from
//! the composition root.

use std::future::Future;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use oxy_config::workspace_source::WorkspaceConfig;

/// Layer-1 preagg cache + renewal threshold, attached by the workspace
/// middleware so handlers can compile semantic queries through the same
/// preagg-aware path the background worker uses. Both fields are `None`
/// when no preagg worker is running (CLI, tests, internal API router).
#[derive(Clone, Default)]
pub struct PreaggCacheCtx {
    pub cache: Option<std::sync::Arc<std::sync::RwLock<RefreshKeyCache>>>,
    pub renewal_threshold_secs: Option<u64>,
}

impl PreaggCacheCtx {
    /// The two values, for `oxy-workspace-runtime`'s context builders, which
    /// take them as plain values (`oxy_workspace_runtime::preagg_context::PreaggParts`)
    /// rather than naming this type (depth E10).
    #[allow(clippy::type_complexity)]
    pub fn parts(
        &self,
    ) -> (
        Option<std::sync::Arc<std::sync::RwLock<RefreshKeyCache>>>,
        Option<u64>,
    ) {
        (self.cache.clone(), self.renewal_threshold_secs)
    }

    /// The renewal threshold to run the read-side freshness check against:
    /// whatever the process published, else **this workspace's own**
    /// `pre_aggregations.refresh_worker.renewal_threshold`.
    ///
    /// The fallback is the point. `None` here does not mean "120" — it means
    /// nobody published a global value, which is the normal state in `--local`
    /// and on any node whose `AppState` predates the preagg worker. Reading the
    /// workspace's config is what keeps the read side on the same number as the
    /// rebuild cycle, so an operator who lengthens the threshold sees both
    /// halves move. Hard-coding `120` at a call site silently desynchronises
    /// them, and the symptom — a rollup considered fresh that the rebuild
    /// considers due, or the reverse — surfaces only as tier flapping.
    ///
    /// Takes the config port (depth G4c): a read-only manager answers this as
    /// well as a working copy, and the anomaly surfaces hold one of each.
    pub fn renewal_threshold_secs_or(&self, config: &dyn WorkspaceConfig) -> u64 {
        self.renewal_threshold_secs.unwrap_or_else(|| {
            oxy_config::preagg_check::resolve_renewal_threshold(
                config.config().pre_aggregations.as_ref(),
            )
            .as_secs()
        })
    }
}

impl<S> FromRequestParts<S> for PreaggCacheCtx
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        let ctx = parts
            .extensions
            .get::<PreaggCacheCtx>()
            .cloned()
            .unwrap_or_default();
        async move { Ok(ctx) }
    }
}
