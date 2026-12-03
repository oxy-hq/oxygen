//! Slack integration tests — OAuth install/state, workspace resolution, user
//! links, uninstall, webhook events and the app-home surface. Moved with the
//! code from `oxy-app`'s `tests/slack/` binary.
//!
//! One binary for the crate; add a case as a `mod` here rather than a new
//! `tests/*.rs`.
//!
//! This binary is MIXED. `slack_app_home` and `slack_webhook_events` are
//! in-process and run fully parallel; the other six call `establish_connection()`
//! against the raw shared `OXY_DATABASE_URL` with no per-test database, and are
//! pinned into `serial-db` by `.config/nextest.toml`. They skip when the var is
//! unset, so only CI would ever surface the race. `oxy-app`'s
//! `authz::shared_db_registry` fails the build if that list drifts.

mod slack_app_home;
mod slack_cross_org_collision;
mod slack_oauth_install;
mod slack_oauth_state;
mod slack_resolution;
mod slack_uninstall;
mod slack_user_links;
mod slack_webhook_events;

#[path = "../../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
/// `oxy-server`'s adapter for this crate's context port (domain S3-3): the
/// run host here is built over the real port.
#[path = "../../../server/src/surface_contexts/slack.rs"]
mod slack_contexts;
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
