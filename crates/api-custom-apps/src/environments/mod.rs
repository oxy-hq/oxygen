//! Sandboxes, environment branches and schedules, non-production, staging
//! holds, an environment's planes, and an app's secrets (each environment's
//! own, moved from the publish group, custom-apps split C10b-prep).
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

/// Whether a catalog app's install has its OLTP store (domain CA4). Beside
/// the migrations, whose catalog install reads it (custom-apps split C5-prep,
/// out of the `oltp` group).
pub(crate) mod catalog_store;
pub mod custom_apps_env_branch;
pub mod custom_apps_env_schedules;
/// A bundle's OLTP and Airhouse migrations: a sandbox's schema, a staging or
/// environment branch, an Airhouse overlay, a catalog install. Out of the
/// `oltp` group with custom-apps split C5-prep: they share no code with the
/// change stream, and most of their callers are this group's.
pub mod custom_apps_migrations;
pub mod custom_apps_nonproduction;
pub mod custom_apps_sandboxes;
pub mod custom_apps_secrets;
pub mod custom_apps_staging_held;
pub mod staging_held;
