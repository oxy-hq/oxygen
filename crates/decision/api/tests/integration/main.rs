//! The `oxy-api-decision` integration group — one binary, like every crate's
//! `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a `mod` here
//! rather than a new top-level `tests/*.rs`.
//!
//! These moved out of the old `oxy-app` `platform` group with the code they test.
//!
//! The database-backed modules reuse the shared per-test harness through the
//! `#[path]` below, so every test gets its own database cloned from a per-run
//! template. That puts this binary in nextest's `db-per-test` group
//! (`.config/nextest.toml`).

#![recursion_limit = "256"]

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;
#[path = "../../../../server/src/decision_ports.rs"]
// The production decision ports (`oxy-server`'s adapters).
#[allow(dead_code)]
mod decision_ports;
#[path = "../../../../tooling/test-utils/harness/durable_run_queue.rs"]
mod durable_run_queue;
#[path = "../../../../tooling/test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
mod no_runtime;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;

mod airdynamic_record;
mod decision_lifecycle;
mod decision_retention;
mod decision_routes;
mod decision_store;
