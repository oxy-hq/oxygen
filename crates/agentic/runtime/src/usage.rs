//! [`LlmUsageReport`], a run's LLM usage with its cost, as the coordinator
//! dashboard shows it.
//!
//! The report joins the runtime's per-run token sums with `agentic-llm`'s
//! pricing table, and no crate under a surface may name both, so the type is
//! here and the computation is `agentic-pipeline`'s (`usage`), reached through
//! [`crate::drivers::AnalyticsRuns::usage_report`] and
//! [`crate::drivers::AnalyticsRuns::usage_reports`] (domain R5). The transport
//! names neither the runtime's token query nor the pricing table.

/// Per-run LLM usage with cost, ready for the dashboard.
///
/// Cost is `None` only when *every* model on the run is missing from the
/// pricing table — better to show `—` than fabricate a number. A
/// partially-priced run (one known model, one new one) reports the cost
/// of the priced portion and lists the unknown model alongside.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LlmUsageReport {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_creation_input_tokens: u64,
    pub cache_read_input_tokens: u64,
    /// Distinct models seen, in order of first appearance.
    pub models: Vec<String>,
    /// Number of completed LLM HTTP rounds (one per `llm_end`).
    pub call_count: u64,
    /// USD cost of the priced portion of the call set. `None` when no
    /// model in `models` is in the pricing table.
    pub cost_usd: Option<f64>,
}
