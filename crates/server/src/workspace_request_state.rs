//! The workspace runtime's request state (depth E11): what `workspace_middleware`
//! reads of the host's `AppState`, built here because the runtime no longer
//! names that type.
//!
//! Self-contained on purpose (it names only `oxy-app-core` and the workspace
//! runtime): the integration groups that mount `workspace_middleware`
//! `#[path]`-include this file, as they include `platform_publisher.rs`, so a
//! test router reads exactly the state production does.

use oxy_app_core::AppState;
use oxy_workspace_runtime::request::workspace_context::WorkspaceRequestState;

/// The seven values the middleware reads, from `state`.
pub fn from_app_state(state: &AppState) -> WorkspaceRequestState {
    WorkspaceRequestState {
        authz: state.authz.clone(),
        platform_db: state.platform_db.clone(),
        agentic_db: state
            .agentic_state
            .as_ref()
            .map(|s| std::sync::Arc::new(s.db.clone())),
        preagg_cache: state.preagg_cache.clone(),
        preagg_renewal_threshold_secs: state.preagg_renewal_threshold_secs,
        semantic_layer_cache: state.semantic_layer_cache.clone(),
        semantic_engine_cache: state.semantic_engine_cache.clone(),
    }
}

/// What [`from_app_state`] reads off a bare `AppState` (`bare_app_state`):
/// `authz` and `platform_db`, no agentic store, no preagg cache and fresh
/// semantic caches. For the integration groups that mount
/// `workspace_middleware` from a crate that does not depend on this binary
/// (domain S1-6c), so cannot name `AppState`.
pub fn from_parts(
    authz: std::sync::Arc<dyn contracts_authz::AuthzEnforcer>,
    platform_db: oxy_app_core::app_state::PlatformDatabase,
) -> WorkspaceRequestState {
    WorkspaceRequestState {
        authz,
        platform_db,
        agentic_db: None,
        preagg_cache: None,
        preagg_renewal_threshold_secs: None,
        semantic_layer_cache: oxy_app_core::workspace_cache::new_semantic_layer_cache(),
        semantic_engine_cache: oxy_app_core::workspace_cache::new_semantic_engine_cache(),
    }
}
