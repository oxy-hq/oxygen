//! `oxy-server`'s integration tests — one binary, per the workspace rule (a new
//! top-level `tests/*.rs` is another full link). Add a case as a `mod`.
//!
//! They live in the composition root because they drive the API **as served**:
//! `oxy-app`'s routes together with the extracted surface crates (`/orgs` and the
//! rest of tenancy is `oxy-api-tenancy`'s), behind the one `/api` auth stack.
//! Only this crate depends on both — which is also why the notification tests
//! that span the custom-app and notifications surfaces live here. So are the
//! surfaces' route-role tests (`route_roles`), which install the real router's
//! declarations beside each surface's own.
//!
//! `token_auth` owns a database cloned from the per-run template, using
//! `oxy-app`'s harness included by path rather than copied (it owns the
//! template database and the stray-database sweep), so `.config/nextest.toml`
//! puts this binary in `db-per-test`.

#[path = "../../../test-utils/harness/mod.rs"]
mod common;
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

// The custom-app agent piece's cases (domain CA3, 2026-12-02): the one-shot ask
// (its wait, cancel, queue and caller), the run stream, the automation run and
// its queue, and the staging and preview holds of both, from
// `oxy-api-custom-apps`' group. They drive `oxy-api-custom-apps-agent`'s
// handlers and executors over `oxy-api-custom-apps`' fixtures and its
// `app.staging.held` writer, so they need both surfaces, and a surface may not
// depend on another, not even for tests (S3). They build on the demo seed, so
// they need `dev-tools` too.
#[cfg(feature = "dev-tools")]
mod ask_wait;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_caller;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_cancel;
#[cfg(feature = "dev-tools")]
mod custom_app_agent_ask_queue;
#[cfg(feature = "dev-tools")]
mod custom_app_procedure_run_attempts;
#[cfg(feature = "dev-tools")]
mod custom_app_procedure_run_queue;
#[cfg(feature = "dev-tools")]
mod custom_app_run_stream_scope;
#[cfg(feature = "dev-tools")]
mod custom_app_stream_wake;
#[cfg(feature = "dev-tools")]
mod preview_automation_run_handlers;
#[cfg(feature = "dev-tools")]
mod recovery_requester_record;
#[cfg(feature = "dev-tools")]
mod staging_agent_ask;
#[cfg(feature = "dev-tools")]
mod staging_agent_ask_handlers;
#[cfg(feature = "dev-tools")]
mod staging_automation_run_handlers;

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
// This group's own since domain CA3: it starts the agent piece's ask.
#[cfg(feature = "dev-tools")]
#[allow(dead_code)]
mod custom_app_agent_ask_caller_fixture;
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/custom_app_procedure_run_fixture.rs"]
#[allow(dead_code)]
mod custom_app_procedure_run_fixture;
// Its halves that name the agent piece's handlers and executor (domain CA3).
#[cfg(feature = "dev-tools")]
#[allow(dead_code)]
mod custom_app_procedure_run_replica;
#[cfg(feature = "dev-tools")]
#[path = "../../../api-custom-apps/tests/integration/staging_agent_ask_fixture.rs"]
#[allow(dead_code)]
mod staging_agent_ask_fixture;
