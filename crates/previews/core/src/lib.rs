//! Workspace previews' **rows**: what the workspace runtime, the workspace
//! middleware, the compile worker and the previews surface (`oxy-api-previews`)
//! read and write about a preview, below all of them.
//!
//! Out of `oxy-app`'s `server::previews` (and the custom-app preview settle,
//! `server::api::projects::automation_run::preview_settle`, which moved on to
//! `oxy_custom_apps::automation_run::preview_settle` on 2026-11-26) on
//! 2026-11-22, the decompose's P1, and re-exported at the old paths, so no
//! caller in `oxy-app` changed:
//!
//! - [`store`]: `workspace_previews`, which branches staff preview, at which
//!   commit, and who asked.
//! - [`registry`], [`ddl`], [`ddl_duckdb`], [`namespace`]: a preview's own
//!   Airhouse schemas, registered before they are created and dropped only when
//!   the preview created them. The Airhouse implementation of the DDL ports is
//!   `oxy_api_previews::ddl_airhouse` since domain D, so this crate names no
//!   `airhouse`.
//! - [`sources`]: the sandbox companies an Airway sample may run against.
//! - [`queue`]: the preview run queue, its sweep and ceiling, the compares
//!   and change checks it queues.
//!
//! The preview pin and the read-only table (what a request pinned to a
//! preview may still call) were here too, from P1/P2 (2026-11-22), until
//! depth E4 (2026-11-29) moved them to the workspace middleware that applies
//! them: `oxy_workspace_runtime::request::{preview_pin, preview_read_only}`.
//!
//! It is its own crate because the preview platform (`agentic_wiring::
//! preview_ctx`, `oxy-workspace-runtime`'s since W5) and these rows named
//! each other: the platform builds on the registry and the DDL, and the queue
//! named the platform's sample kind (now `agentic_core::preview_sample::
//! PREVIEW_SAMPLE_RUN_KIND`, re-exported as [`queue::sample_seed::RUN_KIND`]).
//! `airhouse_duckdb` went to `oxy-workspace-runtime`
//! with the preview connector, and `runtime` with the preview platform (as
//! `preview_runtime`): `internal-docs/domain-boundaries.md`, End state.

pub mod ddl;
pub mod ddl_duckdb;
pub mod namespace;
pub mod queue;
pub mod registry;
pub mod sources;
pub mod store;
