//! The metric-usage port: where an analytics run records which measures and
//! dimensions a resolved semantic query named (domain S3 B1).
//!
//! In the kernel so the workspace runtime, which hands a run its metric sink,
//! names no observability store: `oxy-observability` implements [`MetricUsage`]
//! over its registered `ObservabilityStore` (`oxy_observability::metric_usage`),
//! and `oxy-server` wires it into every `RuntimeHost` as a required value
//! (`crates/server/src/workspace_ports.rs`). There is no no-op implementation
//! here: a host without one does not compile.

/// One analytics query's metric usage: what [`MetricUsage::record_analytics_query`]
/// writes.
#[derive(Debug, Clone, Copy)]
pub struct AnalyticsQueryUsage<'a> {
    pub agent_id: &'a str,
    pub question: &'a str,
    pub measures: &'a [String],
    pub dimensions: &'a [String],
    pub sql: &'a str,
}

/// Where metric usage is recorded.
pub trait MetricUsage: Send + Sync {
    /// Whether a store is registered right now, read at call time. A run
    /// started while none is gets no sink, which keeps its hot path free of a
    /// write that would only be skipped.
    fn is_recording(&self) -> bool;

    /// Record one analytics query's measures and dimensions. Fire-and-forget:
    /// it never blocks the run and a store failure never surfaces as a run
    /// error.
    fn record_analytics_query(&self, usage: AnalyticsQueryUsage<'_>);
}
