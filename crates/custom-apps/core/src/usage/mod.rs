//! What an app's traffic leaves behind: page views and custom events, the
//! queue and sinks that write them, the reads of usage, the per-call trace
//! and the serve path's metrics. The future usage crate (CA1).
//!
//! Grouped here as a pure move (CA0): `lib.rs` re-exports every module at the
//! crate root, so `oxy_custom_apps::<module>` paths are unchanged.

/// What the host learned about one `ctx.*` call, for its trace record.
pub mod call_note;
pub mod call_trace_store;
/// The age-based prune of `app_function_invocations`.
pub mod invocation_retention;
pub mod platform_facts;
pub mod tracking;
pub mod usage_airhouse;
pub mod usage_backfill;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod usage_fixtures;
pub mod usage_queue;
pub mod usage_reads;
pub mod usage_rows;
pub mod usage_writes;
