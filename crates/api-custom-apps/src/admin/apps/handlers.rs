//! Admin endpoints for the customer-apps registry. Gated by oxy_owner_guard
//! at the router layer (mounted under /admin in router/global.rs).
//!
//! One file per resource: `create`, `read` (list, mine, detail), `update`, `delete`,
//! `promote` (publish, unpublish, rollback), `builds`,
//! `batch` and `build_config` (the two public lookups). This file re-exports the
//! handlers the routers, the partner console and the tests name. Run now (`run`)
//! is `oxy-api-custom-apps-operate`'s since custom-apps split C11b.

mod batch;
mod build_config;
mod builds;
mod create;
mod delete;
mod promote;
mod read;
mod update;

pub use batch::{
    batch_delete_apps, batch_promote_latest_apps, batch_publish_apps, batch_unpublish_apps,
};
pub use build_config::{get_build_config, get_org_for_project};
pub use builds::list_builds;
pub use create::create_app;
pub use delete::delete_app;
pub use promote::{publish_app, rollback_app, unpublish_app};
pub use read::{get_app, list_apps, list_apps_scoped, list_my_apps};
pub use update::update_app;

// The moves these handlers make reach the publish saga through the console
// port, `oxy_surface_core::app_lifecycle::AppLifecycle`, whose `AppOpError` and
// `PromoteRefusal` they answer with (custom-apps split C10a).

#[cfg(test)]
#[path = "handlers_tests.rs"]
mod tests;
