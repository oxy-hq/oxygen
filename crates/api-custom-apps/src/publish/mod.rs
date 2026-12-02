//! Publish, promote and rollback, their audit and refusals, build history,
//! scaffolds and templates, and an app's secrets.
//!
//! A group of `oxy-api-custom-apps` modules, kept together because they are cut
//! out as one crate later (domain phase CA3). Each module is re-exported at the
//! crate root, so `oxy_api_custom_apps::<module>` paths still resolve.

pub mod custom_app_template;
/// What a build a sandbox agent token published may not do: the mark, and the
/// promote refusal (out of the `agent` group with domain CA3, 2026-12-02).
pub mod custom_apps_agent_built;
pub mod custom_apps_build_history;
/// `oxyc promote` / `oxyc rollback`, and the one function that moves
/// production's pointer for every writer.
pub mod custom_apps_promote;
pub mod custom_apps_publish;
/// The audit row of a bundle publish, and what one says of a publish token.
pub(crate) mod custom_apps_publish_audit;
pub mod custom_apps_publish_form;
pub mod custom_apps_publish_oidc;
pub mod custom_apps_publish_refusal;
pub mod custom_apps_scaffold;
pub mod custom_apps_secrets;
