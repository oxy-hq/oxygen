//! What a function's entry in `oxy-app.json` declares, as the host reads it:
//! `oxy_custom_apps_runtime::function_manifest::FunctionManifestEntry` (down in
//! the runtime since custom-apps split C6-prep), with its `oxygen` block read
//! as `oxy_custom_apps::platform_access::PlatformActionSpecs`. The two readers
//! that need `oxy-custom-apps` stay here, as [`ManifestEntryExt`].

use std::time::Duration;

use oxy_custom_apps::platform_access::PlatformActionSpecs;

/// The entry every reader in this group parses: the runtime's struct with the
/// `oxygen` block typed, so it accepts and rejects what it always did.
pub(super) type FunctionManifestEntry =
    oxy_custom_apps_runtime::function_manifest::FunctionManifestEntry<PlatformActionSpecs>;

/// The entry's readers that name `oxy-custom-apps`, which the runtime crate
/// may not.
pub(super) trait ManifestEntryExt {
    fn platform_actions(&self) -> Vec<oxy_authz::Action>;
    fn reactive_max_age(&self) -> Option<Duration>;
}

impl ManifestEntryExt for FunctionManifestEntry {
    /// The platform actions this function asks for (fail-closed: nothing
    /// unless a block names exactly what it asks). An org admin's approval is
    /// the host's second gate.
    fn platform_actions(&self) -> Vec<oxy_authz::Action> {
        self.oxygen
            .as_ref()
            .map(oxy_custom_apps::platform_access::PlatformActionSpecs::actions)
            .unwrap_or_default()
    }

    /// How long a result may be reused, when it may: only for a read-only
    /// function with a route that declares `reactive`. `maxAgeSeconds`
    /// defaults and is bounded as publish checks it, so a stored value
    /// outside the bounds is clamped rather than trusted.
    fn reactive_max_age(&self) -> Option<Duration> {
        use oxy_custom_apps::function_read_plane::{DEFAULT_MAX_AGE_SECS, MAX_AGE_SECS};
        if !self.read_only() || self.route == Some(false) {
            return None;
        }
        let reactive = self.reactive.as_ref()?;
        let secs = reactive.max_age_seconds.unwrap_or(DEFAULT_MAX_AGE_SECS);
        Some(Duration::from_secs(secs.clamp(1, MAX_AGE_SECS)))
    }
}

#[cfg(test)]
#[path = "manifest_entry_tests.rs"]
mod tests;
