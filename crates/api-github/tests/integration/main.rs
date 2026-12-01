//! `oxy-api-github`'s integration tests — one binary, per the workspace rule
//! (a new top-level `tests/*.rs` is another full link). Add a case as a `mod`.
//!
//! The DB-backed ones use `oxy-app`'s harness, included by path rather than
//! copied (it owns the per-run template database and the stray-database
//! sweep). They need nextest's process-per-test mode; `.config/nextest.toml`
//! puts this binary in `db-per-test`.
//!
//! Keep each module a top-level file here: `oxy-app`'s `shared_db_registry`
//! scans this directory's `.rs` files, not its subdirectories.
//!
//! The `installation_*` modules are the GitHub App installation-ownership
//! cases (#3753); `installation_fixture` says what they hold to.
//!
//! `webhook_push` is the GitHub App webhook receiver's half of `oxy-app`'s
//! former `platform::compile_push` (the handler moved here on 2026-11-15).

#[path = "../../../test-utils/harness/mod.rs"]
mod common;

mod installation_attach_route;
mod installation_callback;
mod installation_fixture;
mod installation_new_url;
mod webhook_push;

#[path = "../../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
