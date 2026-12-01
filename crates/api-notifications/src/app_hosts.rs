//! The adapter for `oxy_app_core::notifications::ports::AppHosts`: where an
//! app's environment and the admin console are reached, from the deployment's
//! host config (`oxy_host_dispatch`), for the link an email or a Slack message
//! carries ([`crate::channels`]).
//!
//! A surface never imports another (S3), so `oxy-api-custom-apps` holds the
//! same adapter for its own sends. It only reads the host config; what the
//! link is, is decided in `oxy_app_core::notifications::links`.

use oxy_app_core::notifications::ports::AppHosts;
use oxy_host_dispatch::custom_apps_host_dispatch::{admin_base_url, environment_url_for};
use oxy_shared::custom_app_environment::AppEnvironment;

/// The deployment's host config, as `oxy_host_dispatch` reads it.
pub struct HostDispatchHosts;

impl AppHosts for HostDispatchHosts {
    fn admin_base_url(&self) -> Option<String> {
        admin_base_url()
    }

    fn environment_url(
        &self,
        environment: &AppEnvironment,
        org_slug: &str,
        app_slug: &str,
    ) -> Option<String> {
        environment_url_for(environment, org_slug, app_slug)
    }
}
