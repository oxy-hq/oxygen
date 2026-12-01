//! `oxy-api-data-plane`'s integration tests — one binary, per the workspace
//! rule (a new top-level `tests/*.rs` is another full link). Add a case as a
//! `mod`.

mod admin_mount;

#[path = "../../../test-utils/harness/no_compiles.rs"]
mod no_compiles;
#[path = "../../../test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
