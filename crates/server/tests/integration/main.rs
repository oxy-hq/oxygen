//! `oxy-server`'s integration tests — one binary, per the workspace rule (a new
//! top-level `tests/*.rs` is another full link). Add a case as a `mod`.
//!
//! They live in the composition root because they drive the API **as served**:
//! `oxy-app`'s routes together with the extracted surface crates (`/orgs` and the
//! rest of tenancy is `oxy-api-tenancy`'s), behind the one `/api` auth stack.
//! Only this crate depends on both — which is also why the notification tests
//! that span the custom-app and notifications surfaces live here, and billing's
//! past-due notice, which spans billing's and notifications'. So are the
//! surfaces' route-role tests (`route_roles`), which install the real router's
//! declarations beside each surface's own.
//!
//! `token_auth` owns a database cloned from the per-run template, using
//! `oxy-app`'s harness included by path rather than copied (it owns the
//! template database and the stray-database sweep), so `.config/nextest.toml`
//! puts this binary in `db-per-test`.

#[path = "../../../test-utils/harness/mod.rs"]
mod common;
#[path = "../../../api-notifications/tests/integration/platform_notices/fixture.rs"]
mod notices_fixture;
#[path = "../../../api-notifications/tests/integration/notification_categories/fixture.rs"]
mod notification_fixture;
#[path = "../../../test-utils/harness/oltp_fx.rs"]
mod oltp_fx;
#[path = "../../../api-operating-graph/tests/integration/operating_graph_fixture.rs"]
mod operating_graph_fixture;

// Notifications driven through a custom app: the console's "Test notifications"
// (`oxy-api-custom-apps`, reading the catalogue through the port the
// notifications surface implements) and a notification's function action (the
// notifications surface running an app's function). Each needs both surfaces,
// and a surface may not depend on another, so they are the composition root's.
mod console_test_notification;
// The operating graph's `ctx.org` directory and `ctx.user.reach` cases: they
// read two surfaces (depth D5).
mod operating_graph_surfaces;
// Builds on the demo seed (`oxy_server::dev::seed`), compiled only with
// `dev-tools` (on by default) since decompose SD.
#[cfg(feature = "dev-tools")]
mod notification_function_action;
// `oxy compile`'s two `#[ignore]`d CLI smoke tests, from `oxy-app`'s `platform`
// group (decompose T-small, 2026-11-24): this crate builds the binary.
mod compile;
// Billing's past-due notice (decompose B2): `oxy-api-billing` sends it, and
// the notifications surface delivers it, honours (or here, refuses) a mute and
// renders it in the inbox.
mod billing_past_due_notice;
// `oxy-route-catalog`'s tests that build the real router (decompose RT): no
// database, carved out of `db-per-test` in `.config/nextest.toml`.
mod route_catalog;
// The surfaces' route-role tests (decompose TR): the real router's declarations
// beside each surface's, which only a crate depending on both can install.
mod route_roles;
// `oxy-app`'s routing tests that build the real router, up with it (decompose
// LIFT): no database, carved out of `db-per-test` like the two above.
mod routing;
// Local mode's router (decompose LIFT, from `oxy-app`'s `platform` group): it
// builds `api_router(..)`, the unscoped `cleanup_stale_runs` writer, so it is
// pinned into `serial-db` and out of `db-per-test`.
mod local_mode_router;
// The staff-console handlers with no extractor of their own, pinned behind the
// guard their section relies on. It builds `api_router(..)` too, so it is
// pinned into `serial-db` beside `local_mode_router`.
mod admin_guard_pins;
mod token_auth;

// Recovery through the resolver production uses whole: the custom-app ask's
// `CallerRunResolver` (`oxy-api-custom-apps`) over `PreviewRunResolver`
// (`oxy-api-previews`), and a queued chat claimed by `ChatRunExecutor`
// (`oxy-api-threads`) and driven through that resolver. Each case needs two
// surfaces, and a surface may not depend on another (depth E6, 5/5). The
// custom-app cases build on the demo seed, so they need `dev-tools` too.
#[cfg(feature = "dev-tools")]
mod custom_app_ask_recovery;
mod queued_chat_recovery;

// What those cases' fixtures, `#[path]`-included from the groups they came
// from, name under `crate::`.
/// `oxy-server`'s compile dispatcher, under the name the fixtures use.
mod compile_dispatcher {
    pub(crate) use oxy_server::compile_dispatcher::*;
}
/// `oxy-server`'s workspace ports (depth G5b), under the name the fixtures use.
mod workspace_ports {
    pub(crate) use oxy_server::workspace_ports::*;
}
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/custom_app_functions_fixture.rs"]
#[allow(dead_code)]
mod custom_app_functions_fixture;
#[path = "../../../test-utils/harness/no_compiles.rs"]
#[allow(dead_code)]
mod no_compiles;
#[path = "../../../test-utils/harness/no_monitoring.rs"]
#[allow(dead_code)]
mod no_monitoring;
#[cfg(feature = "dev-tools")]
#[path = "../../../test-utils/harness/unconfigured_preview_airhouse.rs"]
#[allow(dead_code)]
mod unconfigured_preview_airhouse;
// The fixture's serve router mounts `crate::serve_state()`, as in its own group.
#[cfg(feature = "dev-tools")]
#[allow(unused_imports)]
pub(crate) use custom_app_functions_fixture::serve_state;
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/custom_app_agent_ask_caller_fixture.rs"]
#[allow(dead_code)]
mod custom_app_agent_ask_caller_fixture;
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/custom_app_procedure_run_fixture.rs"]
#[allow(dead_code)]
mod custom_app_procedure_run_fixture;
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/staging_agent_ask_fixture.rs"]
#[allow(dead_code)]
mod staging_agent_ask_fixture;
