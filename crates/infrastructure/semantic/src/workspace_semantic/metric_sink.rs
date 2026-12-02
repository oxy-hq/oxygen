//! Port for recording analytics metric usage.
//!
//! The domain crate defines what it wants to record (agent, question,
//! measures + dimensions from the resolved semantic query, SQL text).
//! The adapter that writes into `oxy-observability`'s
//! `metric_usage` table lives in `oxy-workspace-runtime`, which implements
//! it without depending on the analytics domain: the port is
//! `agentic-semantic`'s since depth E6, and `agentic_analytics::metric_sink`
//! re-exports it at its old path.
//!
//! Contract:
//! - Implementations must be fire-and-forget — the method returns
//!   synchronously and any I/O must be dispatched async without
//!   blocking the analytics pipeline.
//! - Implementations resolve `trace_id` from the current tracing span
//!   context (`oxy_observability::current_trace_id`). The analytics
//!   solver calls this while the `analytics.tool_call` span is
//!   entered, so `Span::current()` points at a span whose parent chain
//!   reaches `analytics.run`. The react runtime's `query` tool
//!   (`react::tools::UsageRecorder`) calls it inside the loop that
//!   `agentic-pipeline` drives under its own `analytics.run` root.
//! - Errors must be logged and swallowed, not propagated, so metrics
//!   failures never break a run.

use std::sync::Arc;

/// Shared handle passed to the `AnalyticsSolver` and
/// `AnalyticsFanoutWorker` (and attached to a react run's
/// `UsageRecorder`) so every connector execution can record which
/// measures and dimensions were touched.
pub type SharedMetricSink = Arc<dyn AnalyticsMetricSink>;

pub trait AnalyticsMetricSink: Send + Sync + std::fmt::Debug {
    /// Record Tier 1 metric usage (the explicit measures and dimensions
    /// from a resolved semantic query) for a single analytics query
    /// execution. Fire-and-forget — see the module-level contract.
    fn record_analytics_query(
        &self,
        agent_id: &str,
        question: &str,
        measures: &[String],
        dimensions: &[String],
        sql: &str,
    );
}
