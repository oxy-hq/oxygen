//! The metric-tree ops (`explain_metric`, `find_opportunities`,
//! `metric_sensitivity`, `predict_impact`) and the anomaly tools
//! (`list_anomalies`, `detect_anomalies`, `explain_anomaly`): their executors
//! and their [`ToolDef`]s. `crate::react::tools` offers them to the model.
//!
//! [`ToolDef`]: agentic_core::tools::ToolDef

use agentic_core::tools::ToolError;
use serde_json::Value;

pub(crate) mod anomalies;
mod defs;
pub(crate) mod metric_tree;

#[cfg(test)]
mod anomalies_tests;

pub use anomalies::{AnomalyToolContext, execute_anomaly_tool};
pub use defs::{anomaly_tools, metric_tree_tools};
pub use metric_tree::execute_metric_tree_tool;

// ── Shared observability helpers ─────────────────────────────────────────────

/// Emit a visible `tool.input` event on the current span.
pub(crate) fn emit_tool_input(name: &str, params: &Value) {
    let input = serde_json::to_string(params).unwrap_or_default();
    let truncated = truncate_str(&input, 2000);
    tracing::info!(
        name: "tool.input",
        is_visible = true,
        tool_name = %name,
        input = %truncated,
    );
}

/// Emit a visible `tool.output` event on the current span.
pub(crate) fn emit_tool_output(output: &Value) {
    let text = serde_json::to_string(output).unwrap_or_default();
    let truncated = truncate_str(&text, 4000);
    tracing::info!(
        name: "tool.output",
        is_visible = true,
        output = %truncated,
    );
}

/// Emit a visible `tool.error` event on the current span.
pub(crate) fn emit_tool_error(err: &ToolError) {
    tracing::info!(
        name: "tool.output",
        is_visible = true,
        status = "error",
        error = %err,
    );
}

fn truncate_str(s: &str, max: usize) -> String {
    if s.len() <= max {
        s.to_string()
    } else {
        format!("{}… ({} chars total)", &s[..max], s.len())
    }
}
