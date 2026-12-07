//! [`DomainRoutes`] over the host dispatch: the one implementation of the port
//! through which the app domain normalizes a hostname, asks whether a verified
//! one routes, and drops the cached answer after a write. The zones, the
//! resolver and its cache are `oxy_host_dispatch::custom_domain_host`.
//!
//! Moved here from `oxy-api-custom-apps`' `serve::custom_domains::routes`
//! (custom-apps split C7-prep): the console's domain writes and the serve
//! surface's sign-in handoff both use it, and a surface may not name another,
//! so the binary builds it once ([`custom_apps_domain_routes`]) and
//! hands it to each through its router state: the console through
//! `CustomAppsState`, the serve surface through its public state
//! ([`custom_apps_serve_public_state`]).

use async_trait::async_trait;
use oxy_custom_apps::custom_domains::DomainRoutes;
use oxy_host_dispatch::custom_domain_host;
use oxy_shared::hosts::custom_domain::DomainError;

use crate::router::AppState;

/// This process's zones, routing resolver and routing cache.
pub struct HostDispatchDomainRoutes;

#[async_trait]
impl DomainRoutes for HostDispatchDomainRoutes {
    fn normalize(&self, input: &str) -> Result<String, DomainError> {
        custom_domain_host::normalize_domain(input)
    }

    async fn routes_to_an_app(
        &self,
        platform: &oxy_custom_apps::PlatformDatabase,
        domain: &str,
    ) -> bool {
        let Some(candidate) = custom_domain_host::candidate_host(domain) else {
            return false;
        };
        custom_domain_host::resolve(platform.as_ref(), &candidate)
            .await
            .is_some()
    }

    fn invalidate(&self, domain: &str) {
        custom_domain_host::invalidate(domain);
    }
}

/// The custom-domain routing port (`oxy_custom_apps::custom_domains::
/// DomainRoutes`) over the host dispatch: the one implementation, which the
/// console's domain writes and the serve surface's sign-in handoff each take
/// from this door (custom-apps split C7-prep).
pub fn custom_apps_domain_routes() -> std::sync::Arc<dyn DomainRoutes> {
    std::sync::Arc::new(HostDispatchDomainRoutes)
}

/// The serve surface's public state (custom-apps split C7): the platform
/// database port and the one custom-domain routing adapter.
pub fn custom_apps_serve_public_state(
    state: &AppState,
) -> oxy_api_custom_apps_serve::ServePublicState {
    oxy_api_custom_apps_serve::ServePublicState {
        platform: state.platform_db.clone(),
        domain_routes: custom_apps_domain_routes(),
    }
}
