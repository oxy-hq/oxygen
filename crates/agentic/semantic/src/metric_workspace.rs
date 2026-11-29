//! [`MetricWorkspace`], one of the four pieces of `agentic_pipeline::platform::ProjectContext`.
//!
//! `ProjectContext` names types from four crates, so no single crate below the
//! facade can hold it. Since depth E6 it is made of four pieces, each in the
//! crate that owns its types: `ProjectConnectors` in `agentic-connector`,
//! `ModelResolver` in `agentic-llm`, `MetricWorkspace` in `agentic-semantic`
//! and `ProjectHost` in `agentic-runtime`. A host implements the four pieces
//! (and `WorkspaceContext`'s three) and gets `ProjectContext` from the
//! facade's forwarding blanket impl, so it never depends on the facade. A test
//! fake implements `ProjectContext` directly instead, and then must not
//! implement the pieces. The defaults are `ProjectContext`'s, unchanged.

use std::sync::Arc;

use oxy_airlayer_compat::MetricTreeRunner;
use oxy_airlayer_compat::anomaly_store::AnomalyStore;

use crate::metric_sink::SharedMetricSink;

/// What a project's runs record metric usage into, and the metric-tree and
/// anomaly ports its analytics tools read through.
pub trait MetricWorkspace: Send + Sync {
    /// Optional sink for Tier 1 analytics metric usage. Hosts with an
    /// observability backend return an adapter that writes into it;
    /// hosts without one (tests, embedded use) return `None` and
    /// metric recording is a silent no-op. Read by every served analytics
    /// run, on the FSM (`PipelineParams`) and on react
    /// (`react_served::observed`); never by a headless one.
    ///
    /// Default impl returns `None` so existing platform adapters keep
    /// compiling unchanged.
    fn metric_sink(&self) -> Option<SharedMetricSink> {
        None
    }

    /// Optional runner powering the analytics agent's metric-tree tools
    /// (`explain_metric`, `find_opportunities`, `metric_sensitivity`,
    /// `predict_impact`), on the FSM and on react. When `None` those tools
    /// are not exposed to the LLM. Hosts with a semantic model
    /// + connector pool return a runner that loads the layer and executes
    /// airlayer-compiled SQL through their connectors.
    fn metric_tree_runner(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        None
    }

    /// System-mode metric-tree runner — same as [`Self::metric_tree_runner`]
    /// but doesn't gate on a per-request subject + role. Used by the cron
    /// scheduler (no user in scope) and other background paths. Hosts should
    /// return a runner that runs as an admin / service principal; tests and
    /// non-Oxy hosts can leave the default `None`.
    fn metric_tree_runner_system(&self) -> Option<Arc<dyn MetricTreeRunner>> {
        None
    }

    /// Optional anomaly store powering the `list_anomalies` / `detect_anomalies` /
    /// `explain_anomaly` tools: in the FSM's `RootCause` inquiry loop, and on
    /// react. Both runtimes offer them only with a [`Self::metric_tree_runner`]
    /// too, which their executor reads through. When `None` those tools are
    /// not exposed to the LLM. Default impl returns `None`.
    fn anomaly_store(&self) -> Option<Arc<dyn AnomalyStore>> {
        None
    }
}
