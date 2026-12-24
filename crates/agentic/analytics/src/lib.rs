//! The analytics domain: the agent's config, its semantic catalog, the tools
//! of the react loop (`react`) that turn a natural-language question into
//! queries and an answer, and the events and run metadata it stores.

#[doc(hidden)]
pub mod airlayer_compat;
/// The anomaly-store port, owned by `oxy-airlayer-compat` so its platform
/// implementor needs no agentic dependency. Re-exported at its old path.
pub use oxy_airlayer_compat::anomaly_store;
pub mod brief;
pub mod config;
mod connectors;
mod dates;
mod events;
mod exec;
pub mod extension;
mod freshness_hint;
mod llm;
pub mod metric_sink;
/// The metric-tree runner port, owned by `oxy-airlayer-compat` (see
/// [`anomaly_store`]). Re-exported at its old path.
pub use oxy_airlayer_compat::metric_tree_runner;
/// The rollup tier's port ([`RollupReader`]) and the run's [`Rollups`]; the
/// adapter is `agentic_pipeline::rollup_reads` (domain R6).
pub mod preagg_exec;
pub mod react;
mod semantic;
mod ui;

// ── Extension meta facade ────────────────────────────────────────────────────

pub use extension::{
    AnalyticsMigrator, AnalyticsRunMeta, get_run_meta, get_run_metas, insert_run_meta,
    update_run_thinking_mode,
};

// ── Catalog ─────────────────────────────────────────────────────────────────

pub use semantic::SemanticCatalog;

// ── Events ──────────────────────────────────────────────────────────────────

pub use events::{AnalyticsEvent, QuerySource};

// ── LLM ─────────────────────────────────────────────────────────────────────

pub use llm::AnalyticsChatFactory;

// ── Config ──────────────────────────────────────────────────────────────────

pub use agentic_core::llm::ResolvedModelInfo;
pub use config::{AgentConfig, BuildContext, ConfigError};

// ── Brief agents ────────────────────────────────────────────────────────────

pub use brief::{BriefParams, is_brief_agent, start_brief_pipeline};

// ── Rollups ─────────────────────────────────────────────────────────────────

pub use preagg_exec::{RollupPlan, RollupReader, Rollups, rollup_execution_result};

// ── Metric sink port ────────────────────────────────────────────────────────

pub use metric_sink::{AnalyticsMetricSink, SharedMetricSink};

// ── Metric tree runner port ─────────────────────────────────────────────────

pub use metric_tree_runner::{MetricTreeRunner, MetricTreeRunnerError, load_tree};

// ── Freshness ───────────────────────────────────────────────────────────────

/// The ambient data-coverage line a run appends beside the date hint.
pub use freshness_hint::compute_freshness_hint;

// ── Event payload types ─────────────────────────────────────────────────────

pub use agentic_core::analytics_events::{ChartConfig, QueryRequestItem};

// ── UI (crate-internal, used by event_handler below) ────────────────────────

use ui::{analytics_step_summary, analytics_tool_summary};

// ── Event registry ──────────────────────────────────────────────────────────

/// Create a [`DomainHandler`] for registering analytics events with the runtime's
/// [`EventRegistry`].
pub fn event_handler() -> agentic_core::event_registry::DomainHandler {
    use agentic_core::event_registry::{DomainHandler, domain_row_processor};
    use std::sync::Arc;

    DomainHandler {
        processor: domain_row_processor::<AnalyticsEvent>(),
        summary_fn: Arc::new(analytics_step_summary),
        tool_summary_fn: Arc::new(analytics_tool_summary),
        should_accumulate: Some(Arc::new(|et| {
            matches!(
                et,
                "intent_clarified"
                    | "semantic_shortcut_attempted"
                    | "semantic_shortcut_resolved"
                    | "spec_resolved"
                    | "query_generated"
                    | "query_executed"
            )
        })),
    }
}

#[cfg(test)]
mod stored_events_tests;
