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
/// The bundled app templates and the GitHub scaffold an app create opens: app
/// create is their only caller (moved from `publish`, custom-apps split C10a).
pub mod custom_app_template;
pub mod custom_apps_scaffold;
/// The task that copies a workspace's usage history into its Airhouse, and the
/// sweep that queues it.
pub mod custom_apps_usage_backfill;
pub mod custom_apps_usage_purge;
// The demo seed (`seed`, `seed_apps`, `seed_fixture`, `seed_storage`) is
// `oxy-custom-apps-seed`'s since custom-apps split C11c.

// The launcher reads and the console's custom-domain routes (domain CA8,
// 2026-12-06), from `serve`: the workspace launcher, the home widgets, the
// shell context, the person's appearance, the activity and debug reads and
// the data-plane gate chain they share.
/// A person's light/dark mode, which Oxygen and every app follow.
pub mod appearance;
pub mod custom_apps_activity;
pub mod custom_apps_debug;
pub mod custom_apps_gates;
pub mod custom_apps_shell_context;
/// The console's custom-domain routes and the session port implementation they use.
pub mod custom_domains_admin;
pub mod home_widgets;
/// The operator read side of per-app debuggability: `/logs`, `/errors` and the
/// slug-keyed `/invocations` listing, moved from `serve` (domain CA8b, 2026-12-06).
pub mod logs;
pub mod me_apps;
// Source-map resolution for `/errors`, its only caller (custom-apps split
// C7-prep; it sat in `serve` with the route that refuses to serve a map).
pub mod sourcemap;
pub mod workspace_custom_apps;
