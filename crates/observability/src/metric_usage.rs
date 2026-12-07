//! The kernel's [`MetricUsage`] port over the registered
//! [`ObservabilityStore`]: an analytics run's measures and dimensions written
//! as Tier 1 metric usage records (`observability_metric_usage`).
//!
//! Out of `oxy-workspace-runtime`'s `metric_sink` in domain S3 B1, so the
//! runtime names the port and not this crate. `oxy-server` wires [`port`] into
//! every `RuntimeHost`. The store is read at call time, never captured: a host
//! is built at boot and per request, and a store the boot retry registers
//! later must still be written to.

use std::collections::HashSet;
use std::sync::Arc;

use oxy_shared::metric_usage::{AnalyticsQueryUsage, MetricUsage};

use crate::{MetricUsageRecord, ObservabilityStore, current_trace_id};

/// Source-type label written to `observability_metric_usage.source_type`.
/// Kept in sync with `oxy_api_observability::metrics::types::SourceType::Analytics`.
const SOURCE_TYPE: &str = "analytics";

/// The port's one production implementation, over the process-wide store
/// ([`crate::global`]).
#[derive(Debug, Default, Clone, Copy)]
pub struct ObservabilityMetricUsage;

/// What `oxy-server` hands every `RuntimeHost`.
pub fn port() -> &'static dyn MetricUsage {
    &ObservabilityMetricUsage
}

impl MetricUsage for ObservabilityMetricUsage {
    fn is_recording(&self) -> bool {
        // A run with `OXY_OBSERVABILITY_BACKEND` unset (or an unrecognised label)
        // leaves the global as `None` — not `--enterprise`, which does not gate
        // observability.
        crate::global::get_global().is_some()
    }

    fn record_analytics_query(&self, usage: AnalyticsQueryUsage<'_>) {
        let AnalyticsQueryUsage {
            agent_id,
            question,
            measures,
            dimensions,
            sql,
        } = usage;
        if measures.is_empty() && dimensions.is_empty() {
            tracing::debug!("ObservabilityMetricUsage: no measures or dimensions — skipping");
            return;
        }

        let Some(store) = crate::global::get_global() else {
            tracing::warn!(
                "ObservabilityMetricUsage: skipping — global ObservabilityStore not initialized"
            );
            return;
        };
        let store: Arc<dyn ObservabilityStore> = Arc::clone(store);

        let trace_id = current_trace_id().unwrap_or_default();
        if trace_id.is_empty() {
            tracing::warn!(
                "ObservabilityMetricUsage: skipping — current_trace_id() returned empty \
                 (no active SpanCollectorLayer span in scope)"
            );
            return;
        }

        let context_json = build_context_json(question, sql, measures, dimensions);
        let context_types = r#"["Question","SQL","SemanticQuery"]"#.to_string();
        let source_ref = agent_id.to_string();

        let mut records: Vec<MetricUsageRecord> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for name in measures.iter().chain(dimensions.iter()) {
            if !seen.insert(name.clone()) {
                continue;
            }
            records.push(MetricUsageRecord {
                metric_name: name.clone(),
                source_type: SOURCE_TYPE.to_string(),
                source_ref: source_ref.clone(),
                context: context_json.clone(),
                context_types: context_types.clone(),
                trace_id: trace_id.clone(),
            });
        }

        if records.is_empty() {
            return;
        }

        // Fire-and-forget: the pipeline must not block on this write,
        // and a store failure must never surface as a pipeline error.
        tokio::spawn(async move {
            if let Err(e) = store.store_metric_usages(records).await {
                tracing::warn!(error = %e, "failed to write analytics metric usage records");
            }
        });
    }
}

fn build_context_json(
    question: &str,
    sql: &str,
    measures: &[String],
    dimensions: &[String],
) -> String {
    let semantic = serde_json::json!([{
        "measures": measures,
        "dimensions": dimensions,
    }]);
    let items = serde_json::json!([
        { "type": "question", "content": question },
        { "type": "sql", "content": sql },
        { "type": "semantic", "content": semantic },
    ]);
    serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string())
}
