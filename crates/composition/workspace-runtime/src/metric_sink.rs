//! Host adapter for [`oxy_airlayer_compat::query::AnalyticsMetricSink`]: hands a run's
//! metric usage (the measures and dimensions from a resolved semantic query)
//! to the host's [`MetricUsage`] port.
//!
//! The domain crate (`agentic-analytics`) depends only on the sink trait, and
//! this crate only on the kernel port: since domain S3 B1 the write into the
//! observability store is `oxy_observability::metric_usage`'s, which
//! `oxy-server` wires into the `RuntimeHost` (`RuntimeHostParts::metric_usage`).

use oxy_airlayer_compat::query::AnalyticsMetricSink;
use oxy_shared::metric_usage::{AnalyticsQueryUsage, MetricUsage};

/// Adapter: implements [`AnalyticsMetricSink`] over the host's port.
#[derive(Clone, Copy)]
pub struct OxyAnalyticsMetricSink {
    usage: &'static dyn MetricUsage,
}

impl OxyAnalyticsMetricSink {
    pub fn new(usage: &'static dyn MetricUsage) -> Self {
        Self { usage }
    }
}

impl std::fmt::Debug for OxyAnalyticsMetricSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OxyAnalyticsMetricSink")
            .finish_non_exhaustive()
    }
}

impl AnalyticsMetricSink for OxyAnalyticsMetricSink {
    fn record_analytics_query(
        &self,
        agent_id: &str,
        question: &str,
        measures: &[String],
        dimensions: &[String],
        sql: &str,
    ) {
        self.usage.record_analytics_query(AnalyticsQueryUsage {
            agent_id,
            question,
            measures,
            dimensions,
            sql,
        });
    }
}
