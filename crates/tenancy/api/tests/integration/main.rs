//! `oxy-api-tenancy`'s integration tests — one binary, per the workspace rule
//! (a new top-level `tests/*.rs` is another full link). Add a case as a `mod`.

//! The DB-backed ones moved out of `oxy-app`'s `tests/platform/` with the
//! tenancy handlers and keep using `oxy-app`'s harness, included by path rather
//! than copied (it owns the per-run template database and the stray-database
//! sweep). Like `oxy-api-frontline`'s, they need nextest's process-per-test
//! mode; `.config/nextest.toml` puts this binary in `db-per-test`.

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

mod access_audit;
mod access_fixture;
mod admin_factory_access;
mod admin_staff_scope_directories;
mod app_audience_differential;
mod member_removal;
mod onboarding_write_guards;
mod one_workspace_per_org;
mod org_default_workspace;
// From `oxy-app`'s `authz` group (decompose T-small, 2026-11-24). It does not
// use the harness: it calls `establish_connection()` on the SHARED database, so
// `.config/nextest.toml` pins it into `serial-db`, out of `db-per-test`.
mod org_invitations;
mod org_role_map;
mod workspace_repository_columns;

#[path = "../../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

/// `oxy-server`'s `IdeForwarder`, the other port the workspace middleware is
/// mounted with (depth E10: its fail-safe relay to the ide node).
#[path = "../../../../server/src/ide_forwarder.rs"]
mod ide_forwarder;
/// The relay `ide_forwarder` calls, `oxy-server`'s since domain S2-j (it was
/// `oxy_surface_core::pods::ide_proxy`), included beside it so the forwarder
/// relays exactly as production's does.
#[path = "../../../../server/src/ide_proxy.rs"]
mod ide_proxy;
/// `oxy-server`'s `PlatformPublisher`, for the routers here that mount
/// `workspace_middleware` (depth E6, 5/5: the workspace runtime publishes the
/// facade's platform handle through it).
#[path = "../../../../server/src/platform_publisher.rs"]
mod platform_publisher;
/// `oxy-server`'s builder of the workspace middleware's request state (depth
/// E11: the runtime no longer names `AppState`). The tests build it with
/// `from_parts`, since this crate cannot name `AppState` (domain S1-6c).
#[path = "../../../../server/src/workspace_request_state.rs"]
mod workspace_request_state;
