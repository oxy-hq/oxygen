//! How a request's host picks what serves it: a custom-app subdomain
//! (`custom_apps_host_dispatch`), a bare org subdomain (`org_host_dispatch`), a
//! customer's verified custom domain (`custom_domain_host`) and the app
//! environment a request addresses (`custom_app_env_request`), plus the gate's
//! refusal shapes (`gate_response`), the fleet-wide job claim
//! (`fleet_claim`) and the base URL of a link a request causes (`link_base`).
//!
//! # Where it sits
//!
//! T1, over the kernel only (`entity`, its `PlatformDb` port, and
//! `oxy-shared`), with sea-orm (`internal-docs/crate-tiers.md`, depth D5). It
//! came out of `oxy-surface-core` (whose re-exports at the old paths went in
//! domain S2-c, when app-core stopped depending on this crate), so that `oxy-custom-apps` (T2) can read the hosts without
//! depending on app-core, and app-core can re-tier to T2 beside it.
//!
//! # Ports
//!
//! The two middlewares take a [`HostDispatch`] state, built by `oxy-server`
//! and mounted with `from_fn_with_state`: the hosts this deployment answers on
//! and the platform database a custom-domain or org-subdomain lookup reads. It
//! is a required argument, so a mount without it does not compile. The
//! zero-argument host helpers read the ambient [`hosts::current`] instead
//! (see that module for why, and for the follow-up that removes it).

use std::sync::Arc;

use entity::platform_db::PlatformDb;
use oxy_shared::errors::OxyError;

pub mod custom_app_env_request;
pub mod custom_apps_host_dispatch;
pub mod custom_domain_host;
pub mod fleet_claim;
pub mod gate_response;
pub mod hosts;
pub mod link_base;
pub mod org_host_dispatch;

pub use hosts::HostsConfig;

/// What the host-dispatch middlewares need: the hosts this deployment answers
/// on, and the platform database a custom-domain or org-subdomain lookup
/// reads. `oxy-server` builds it once at boot and hands it to both
/// middlewares with `from_fn_with_state`.
#[derive(Clone)]
pub struct HostDispatch {
    pub hosts: Arc<HostsConfig>,
    pub db: Arc<dyn PlatformDb<Error = OxyError>>,
}

impl HostDispatch {
    pub fn new(hosts: Arc<HostsConfig>, db: Arc<dyn PlatformDb<Error = OxyError>>) -> Self {
        Self { hosts, db }
    }
}

/// A [`HostDispatch`] for this crate's middleware tests: the hosts from the
/// environment, and a database that refuses every connect, so a lookup reads
/// as a transient failure (the request falls through as an unknown host).
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;

    use entity::platform_db::{ConnectFuture, PlatformDb};
    use oxy_shared::errors::OxyError;

    use super::HostDispatch;

    struct NoDatabase;

    impl PlatformDb for NoDatabase {
        type Error = OxyError;

        fn connect(&self) -> ConnectFuture<'_, OxyError> {
            Box::pin(std::future::ready(Err(OxyError::from(
                "no database in host-dispatch unit tests".to_string(),
            ))))
        }

        fn master_key_text_for_signing(&self) -> Option<String> {
            None
        }

        fn seal(&self, _plaintext: &[u8]) -> Result<Vec<u8>, OxyError> {
            Err(OxyError::from("no master key in tests".to_string()))
        }

        fn open(&self, _sealed: &[u8]) -> Result<Vec<u8>, OxyError> {
            Err(OxyError::from("no master key in tests".to_string()))
        }

        fn seal_bound(&self, plaintext: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.seal(plaintext)
        }

        fn open_bound(&self, sealed: &[u8], _aad: &[u8]) -> Result<Vec<u8>, OxyError> {
            self.open(sealed)
        }
    }

    pub(crate) fn dispatch() -> HostDispatch {
        HostDispatch::new(Arc::new(crate::hosts::from_env()), Arc::new(NoDatabase))
    }
}
