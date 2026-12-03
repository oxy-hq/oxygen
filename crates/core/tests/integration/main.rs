//! Integration tests for `oxy (core)`, in ONE binary.
//!
//! Cargo compiles every `tests/*.rs` into its own executable, each statically
//! linking the whole dependency graph — so a test *file* costs a link, not just
//! a compile. Grouping keeps that cost proportional to crates rather than to
//! files. Add a case as a `mod` below, not as a new `tests/*.rs`.
//!
//! See `internal-docs/testing.md` for the cost model.

// `artifact_naming_agrees` and `walker_storage_divergence` came from `oxy-app`'s
// `platform` group (decompose T-small, 2026-11-24): both read only `oxy` and
// `oxy-compile`, which core depends on.
mod artifact_naming_agrees;
mod config_parsing;
mod omni_query_workflow;
// `semantic_variables` spawned `oxy run` to show an automation parses; with
// `oxyc run` (2026-11-24) it is `agentic-automation`'s `fixture_parse_tests`,
// which parses the fixture with the type the server runs it as.
mod serve;
mod strict_validation;
// `sync` moved to `oxy-api-workspace-config`'s integration group
// (`sync_render`) with the render it drives (domain S7, F8).
// `validation` pinned the one-release `oxy validate` stub; the stub was
// deleted 2026-11-26 (its checks live in `oxyc validate`, `validate-parity.test.ts`).
mod walker_storage_divergence;
