//! The read side of custom domains, as this domain needs it: the one spelling a
//! hostname is stored in, whether a verified one routes to an app, and dropping
//! the cached routing answer after a write. Implemented over the host dispatch
//! (its zones, resolver and cache) by `oxy-server` (`HostDispatchDomainRoutes`),
//! which hands it to the surfaces through their router state (custom-apps split
//! C7-prep).

use async_trait::async_trait;
use oxy_shared::hosts::custom_domain::DomainError;

#[async_trait]
pub trait DomainRoutes: Send + Sync {
    /// The one spelling of a hostname a customer typed, refusing anything that
    /// is not a plain public hostname or sits in one of this deployment's own
    /// zones.
    fn normalize(&self, input: &str) -> Result<String, DomainError>;

    /// `true` when `domain` is a verified custom domain that routes to an app,
    /// read through the routing cache.
    async fn routes_to_an_app(&self, platform: &crate::PlatformDatabase, domain: &str) -> bool;

    /// Drop this process's cached routing answer for `domain`, after a write
    /// to its row commits.
    fn invalidate(&self, domain: &str);
}
