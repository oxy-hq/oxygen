//! The workspace runtime's request state (depth E11): what `workspace_middleware`
//! reads of the host's `AppState`, built here because the runtime no longer
//! names that type.
//!
//! Self-contained on purpose (it names only `oxy-surface-core` and the workspace
//! runtime): the integration groups that mount `workspace_middleware`
//! `#[path]`-include this file, as they include `platform_publisher.rs`, so a
//! test router builds the state production does. The builder from `AppState`
//! is `crate::app_state::workspace_request_state` since domain S1-6c: a crate
//! that includes this file cannot name `AppState`.

use oxy_workspace_runtime::request::workspace_context::WorkspaceRequestState;

/// What `crate::app_state::workspace_request_state` reads off a bare `AppState`
/// (`bare_app_state`):
/// `authz` and `platform_db`, no agentic store, no preagg cache and fresh
/// semantic caches. For the integration groups that mount
/// `workspace_middleware` from a crate that does not depend on this binary
/// (domain S1-6c), so cannot name `AppState`.
pub fn from_parts(
    authz: std::sync::Arc<dyn oxy_authz::AuthzEnforcer>,
    platform_db: oxy_surface_core::app_state::PlatformDatabase,
) -> WorkspaceRequestState {
    WorkspaceRequestState {
        authz,
        platform_db,
        agentic_db: None,
        preagg_cache: None,
        preagg_renewal_threshold_secs: None,
        semantic_layer_cache: oxy_surface_core::workspace_cache::new_semantic_layer_cache(),
        semantic_engine_cache: oxy_surface_core::workspace_cache::new_semantic_engine_cache(),
    }
}
