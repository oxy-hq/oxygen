//! A published build's bytes: where its files live (`build_store`), the byte
//! cache in front of them, their build-time brotli copies, the manifest the
//! service worker reads, and how a long-open tab picks up a new build. The
//! future bundles crate (CA1).
//!
//! Grouped here as a pure move (CA0): `lib.rs` re-exports every module at the
//! crate root, so `oxy_custom_apps::<module>` paths are unchanged.
//!
//! What a publish checks a bundle against also lives here (domain CA2, moved
//! down from `oxy-api-custom-apps` so that publish, the console and the event
//! schema checks share it without naming each other): gate 1's byte-level
//! checks (`bundle_validation`), the function-schema subset
//! (`function_schema`), and the rule for whether a build records where its
//! code came from (`build_provenance`); and the record of every publish
//! attempt (`publish_attempts`).

/// The in-process cache of function artifacts (`functions/<name>.js`).
pub mod artifact_cache;
pub mod asset_manifest;
pub mod build_provenance;
pub mod build_store;
pub mod bundle_validation;
/// The per-build preferences for the browser-side runtime, from `oxy-app.json`.
pub mod client_prefs;
/// A function's `access`: who may call its route, and what publish refuses.
pub mod function_access;
/// A function's `concurrency`: the group its queued runs share.
pub mod function_concurrency;
/// A function's `mail`: the one function that takes the app's inbound email.
pub mod function_mail;
/// A function's `readOnly` and `reactive`: what publish refuses.
pub mod function_read_plane;
pub mod function_schema;
/// `insights` in `oxy-app.json`: session replay, masking, surveys.
pub mod insights;
/// The manifest's `pipelines` and the functions it names: what publish refuses.
pub mod pipelines;
pub mod precompress;
/// Every publish, failed ones included, and how long each of its stages took.
pub mod publish_attempts;
/// `insights.surveys` in `oxy-app.json`: the in-app surveys an app declares.
pub mod survey_defs;
pub mod updates;

/// The checks publish runs on each function's own manifest entry, after its
/// name: its schemas, its `access`, its `concurrency`, then its `mail`. The first refusal.
pub fn check_function_entries(
    specs: &[(String, serde_json::Value)],
) -> Result<(), bundle_validation::BundleValidation> {
    function_schema::check_functions(specs)?;
    function_access::check_all(specs)?;
    function_concurrency::check_functions(specs)?;
    function_mail::check_functions(specs)
}
