//! The checks run on every build that reaches staging.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

/// Promote checks: every build that reaches staging is checked, results on the build.
pub mod custom_apps_build_checks;
