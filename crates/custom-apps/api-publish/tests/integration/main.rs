//! The publish saga's integration tests (`oxy-api-custom-apps-publish`,
//! custom-apps split C10b): the workspace a publish lands in, the app-events
//! schema checks and the decision levers a move claims.
//!
//! One binary for the crate; add a case as a `mod` here rather than a new
//! `tests/*.rs`. A test that also drives another custom-apps surface stays in
//! `oxy-api-custom-apps`' group, which reaches this crate through `oxy-server`'s
//! door (`oxy_server::custom_apps_publish_door`), never a dependency.

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

/// The seeding and pointer helpers the app-environment tests share, under the
/// name `oxy-api-custom-apps`' group gives them.
#[path = "../../../../tooling/test-utils/harness/custom_apps/app_environments_fixture.rs"]
mod app_environments;
/// The publish entry points over the seam's publisher.
#[path = "../../../../tooling/test-utils/harness/custom_apps/publishing_fixture.rs"]
mod publishing;

mod app_events_schemas;
mod custom_apps_publish_workspace;
mod decision_lever_owners;

/// The publisher `oxy-server`'s seam builds, for the tests that drive a
/// publish or a promote directly.
pub(crate) fn publisher() -> oxy_custom_apps::publisher::Publisher {
    oxy_server::custom_apps_publisher()
}
