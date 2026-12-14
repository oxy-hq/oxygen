//! The per-build preferences for the platform's browser-side runtime (service
//! worker, usage instrumentation, update policy, session insights), read from
//! `oxy-app.json` at publish and carried in the build's asset manifest
//! ([`crate::asset_manifest::AssetManifest::client`]).

use serde::{Deserialize, Serialize};

/// Per-app opt-outs for the platform's browser-side runtime, read from the
/// bundle's `oxy-app.json` at publish and carried in the asset manifest.
///
/// They live **here** rather than on the `apps` row because they are properties
/// of a *build*: an author who turns the service worker off does so in the
/// manifest they ship, and a rollback should restore the setting the rolled-back
/// build was published with. Carrying them in the document the serve path
/// already fetches also means reading them costs nothing extra.
///
/// Both default **on**. An app that says nothing gets the worker and the
/// instrumentation, which is the whole point — "add tracking to all custom
/// apps" is not a thing you can achieve with an opt-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientPrefs {
    /// `performance.serviceWorker: false` in `oxy-app.json`.
    pub service_worker: bool,
    /// `analytics: false` in `oxy-app.json`. Note this only silences the
    /// *client* runtime — the server still records one view row per HTML
    /// navigation, which no app can opt out of and which is what the Activity
    /// tab's floor has always been.
    pub analytics: bool,
    /// `performance.autoUpdate` in `oxy-app.json`: `true`, `false` or
    /// `"prompt"` — how this build's open tabs take a newer build. Absent
    /// means the platform default (`updates`). `#[serde(default)]`
    /// so a manifest written before the field existed reads as "platform".
    #[serde(default)]
    pub auto_update: crate::updates::AppUpdatePolicy,
    /// `insights` in `oxy-app.json`: session replay and the masking it
    /// records under. Unlike the two above it defaults **off** — see
    /// [`crate::insights`]. `#[serde(default)]` so a manifest published before
    /// the field existed reads as off.
    #[serde(default)]
    pub insights: crate::insights::InsightsPrefs,
}

impl Default for ClientPrefs {
    fn default() -> Self {
        Self {
            service_worker: true,
            analytics: true,
            auto_update: crate::updates::AppUpdatePolicy::Platform,
            insights: crate::insights::InsightsPrefs::default(),
        }
    }
}

impl ClientPrefs {
    /// Read the opt-outs out of a raw `oxy-app.json`.
    ///
    /// Takes the untyped value rather than `OxyAppManifest` because publish
    /// already holds the raw JSON at the point the asset manifest is built, and
    /// because an unreadable or absent block must mean "defaults", never an
    /// error: a typo in an optional performance hint is not a reason to fail a
    /// publish.
    pub fn from_manifest_json(manifest: Option<&serde_json::Value>) -> Self {
        let Some(manifest) = manifest else {
            return Self::default();
        };
        Self {
            service_worker: manifest
                .get("performance")
                .and_then(|p| p.get("serviceWorker"))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            analytics: manifest
                .get("analytics")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            auto_update: auto_update_policy(
                manifest
                    .get("performance")
                    .and_then(|p| p.get("autoUpdate")),
            ),
            insights: crate::insights::InsightsPrefs::from_manifest_json(manifest),
        }
    }
}

/// `performance.autoUpdate` → the build's update policy. Anything unreadable
/// is "platform", for the same reason as the other hints: an optional value
/// must not be able to fail a publish.
fn auto_update_policy(value: Option<&serde_json::Value>) -> crate::updates::AppUpdatePolicy {
    use crate::updates::AppUpdatePolicy;
    match value {
        Some(serde_json::Value::Bool(true)) => AppUpdatePolicy::Auto,
        Some(serde_json::Value::Bool(false)) => AppUpdatePolicy::Never,
        Some(serde_json::Value::String(s)) if s == "prompt" => AppUpdatePolicy::Prompt,
        _ => AppUpdatePolicy::Platform,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_prefs_default_on_and_opt_out_explicitly() {
        assert_eq!(
            ClientPrefs::from_manifest_json(None),
            ClientPrefs::default()
        );
        assert!(ClientPrefs::default().service_worker && ClientPrefs::default().analytics);

        let opted_out = serde_json::json!({
            "schemaVersion": 2,
            "slug": "x",
            "performance": { "serviceWorker": false },
            "analytics": false
        });
        let prefs = ClientPrefs::from_manifest_json(Some(&opted_out));
        assert!(!prefs.service_worker);
        assert!(!prefs.analytics);
        assert_eq!(prefs.auto_update, crate::updates::AppUpdatePolicy::Platform);

        // A manifest that says nothing, or says something unreadable, gets the
        // defaults rather than an error — an optional hint must not be able to
        // change whether a publish succeeds.
        let noise = serde_json::json!({ "performance": "yes please", "analytics": 7 });
        assert_eq!(
            ClientPrefs::from_manifest_json(Some(&noise)),
            ClientPrefs::default()
        );
    }
}
