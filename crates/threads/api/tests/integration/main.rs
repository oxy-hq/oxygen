//! The `oxy-api-threads` integration group — one binary, like every crate's
//! `tests/integration/` (see the repo `CLAUDE.md`). Add a case as a `mod`
//! here rather than a new top-level `tests/*.rs`.
//!
//! It reuses `oxy-app`'s per-test harness through the `#[path]` below — the same
//! file the `oxy-app` groups include — so a test that opens a database gets its
//! own, cloned from a per-run template. That puts this binary in nextest's
//! `db-per-test` group (`.config/nextest.toml`), all but `thread_role_guards`.

// `queued_chat_run` drives an agentic-http route and the notice it sends in one
// async body, which needs a type-layout depth past the default 128 (as in
// `oxy-workspace-runtime`'s group, where it came from).
#![recursion_limit = "256"]

#[path = "../../../../tooling/test-utils/harness/mod.rs"]
mod common;

// Rehomed from `oxy-app`'s `platform` group with the staff console's Explorer
// (admin split, PR 1). Its own database per test.
mod admin_explorer_staff_scope;
// Rehomed from `oxy-app`'s `platform` group with the chat handlers it drives
// (2026-11-16). Its own database per test.
mod chat_org_standing;
// Up from `oxy-workspace-runtime`'s group with the chat run's executor
// (depth E6 4/5): a queued chat driven by `chat_run::ChatRunExecutor`. Its own
// database per test.
mod queued_chat_run;
// Rehomed from `oxy-app`'s `authz` group with the thread handlers it drives
// (2026-11-16). In-process: no database, fully parallel.
mod thread_role_guards;

/// `oxy-server`'s compile dispatcher, for `queued_chat_run`'s runtime host, as
/// `oxy-workspace-runtime`'s and `oxy-api-previews`' groups include it.
/// Only its factory is used here, hence the `dead_code` allowance.
#[path = "../../../../server/src/compile_dispatcher.rs"]
#[allow(dead_code)]
mod compile_dispatcher;
#[path = "../../../../tooling/test-utils/harness/no_monitoring.rs"]
mod no_monitoring;
#[path = "../../../../tooling/test-utils/harness/open_llm_gate.rs"]
mod open_llm_gate;
/// `oxy-server`'s adapter for this crate's requester-context port (domain
/// S3-3): the executors here run over the real port.
#[path = "../../../../server/src/surface_contexts/threads.rs"]
mod requester_contexts;
#[path = "../../../../server/src/workspace_ports.rs"]
// The real workspace ports (depth G5b): oxy-server's opener and DuckDB pool.
#[allow(dead_code)]
mod workspace_ports;
