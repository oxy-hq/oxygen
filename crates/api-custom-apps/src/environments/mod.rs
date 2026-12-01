//! Sandboxes, environment branches and schedules, non-production, staging
//! holds and an environment's planes.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod custom_apps_env_branch;
pub mod custom_apps_env_schedules;
pub mod custom_apps_nonproduction;
pub mod custom_apps_planes;
pub mod custom_apps_sandboxes;
pub mod custom_apps_staging_held;
pub mod staging_held;
