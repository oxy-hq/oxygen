//! What an app's traffic leaves behind: page views and custom events, the
//! queue and sinks that write them, the reads of usage, the per-call trace
//! and the serve path's metrics. The future usage crate (CA1).
//!
//! Grouped here as a pure move (CA0): `lib.rs` re-exports every module at the
//! crate root, so `oxy_custom_apps::<module>` paths are unchanged.

pub mod availability;
pub mod call_trace;
pub mod call_trace_store;
/// How many open tabs still run an older build than the live one (domain CA2,
/// moved down from `oxy-api-custom-apps`: the fleet table and the per-app
/// availability panel both read it).
pub mod open_builds;
pub mod telemetry;
pub mod tracking;
pub mod usage_airhouse;
pub mod usage_backfill;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod usage_fixtures;
pub mod usage_probe;
pub mod usage_queue;
pub mod usage_reads;
pub mod usage_rows;
pub mod usage_writes;
