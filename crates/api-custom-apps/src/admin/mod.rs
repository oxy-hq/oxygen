//! The staff console's custom-app handlers: `/api/customer-apps`, and the CI
//! publish tokens, `/api/admin/app-publish-tokens` (`app_publish_tokens`, out
//! of `oxy-app`'s `admin::app_publish_tokens` in the admin split, PR 2),
//! mounted through the admin seam — see [`crate::admin_sections`].

pub mod app_publish_tokens;
pub mod apps;
/// The console's sandbox-agent refusal tables (out of the `agent` group with
/// domain CA3, 2026-12-02).
pub mod custom_apps_agent_refusal;
pub mod oxy_access;

// The rest of the `admin` group (domain phase CA3), re-exported at the crate root.
pub mod catalog_installs;
/// The task that copies a workspace's usage history into its Airhouse, and the
/// sweep that queues it.
pub mod custom_apps_usage_backfill;
pub mod custom_apps_usage_purge;
pub mod seed;
pub mod seed_apps;
pub mod seed_fixture;
pub mod seed_storage;
