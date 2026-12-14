//! A build's own preferences, applied to the runtime config its pages are
//! rendered with. Per BUILD — never per viewer — so the memoized render keyed
//! by build stays valid. A build with no asset manifest keeps the defaults.

use oxy_custom_apps::asset_manifest::ClientPrefs;

use super::sources::AppRuntimeConfig;

impl AppRuntimeConfig {
    pub(super) fn apply_build_prefs(&mut self, prefs: &ClientPrefs) {
        self.service_worker = prefs.service_worker;
        self.analytics = prefs.analytics;
        self.updates = oxy_custom_apps::updates::runtime_mode(
            oxy_custom_apps::updates::platform_mode(),
            prefs.auto_update,
        );
        // Recording follows the usage opt-out too: `analytics: false` wins.
        // Surveys are the app asking, so they reach the page either way.
        self.insights = prefs.insights.for_page(prefs.analytics);
    }
}
