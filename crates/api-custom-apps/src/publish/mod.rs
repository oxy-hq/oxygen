//! Publish, promote and rollback, their audit and refusals, build history,
//! scaffolds and templates, and an app's secrets.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod custom_app_template;
pub mod custom_apps_build_history;
pub mod custom_apps_open_builds;
/// `oxyc promote` / `oxyc rollback`, and the one function that moves
/// production's pointer for every writer.
pub mod custom_apps_promote;
pub mod custom_apps_publish;
/// Every publish, failed ones included, and how long each of its stages took.
pub mod custom_apps_publish_attempts;
/// The audit row of a bundle publish, and what one says of a publish token.
pub(crate) mod custom_apps_publish_audit;
pub mod custom_apps_publish_form;
pub mod custom_apps_publish_oidc;
pub mod custom_apps_publish_refusal;
pub mod custom_apps_scaffold;
pub mod custom_apps_secrets;
