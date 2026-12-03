//! Port for recording analytics metric usage: `agentic-semantic`'s since
//! depth E6 (`oxy_airlayer_compat::query::metric_sink`, where the contract is stated),
//! so `oxy-workspace-runtime` implements it without depending on this domain.
//! Re-exported here at its old path; `react_boundary_guard` names this module.

pub use oxy_airlayer_compat::query::metric_sink::{AnalyticsMetricSink, SharedMetricSink};
