//! [`ToolDef`]s for the metric-tree and anomaly tools: what the model reads
//! about each one. `strict` is off throughout: descriptions drive selection, and
//! `ToolError::BadParams` catches a malformed call at dispatch.

use agentic_core::tools::ToolDef;
use serde_json::json;

// ── Metric-tree tools ────────────────────────────────────────────────────────
//
// Surfaced when the workspace has a semantic model AND a
// `MetricTreeRunner` is wired in. The four tools cover the airlayer
// metric-tree op surface:
//
// - `explain_metric`     — period-over-period root cause analysis
// - `find_opportunities` — segment opportunity sizing
// - `metric_sensitivity` — rank declared drivers of a measure
// - `predict_impact`     — propagate hypothetical deltas through the tree

const TARGET_DESC: &str = "The measure as `view.measure`, for example `orders.net_revenue`. \
    Find it with `search` or `read` in the view files.";

const EXPLAIN_METRIC_DESC: &str = "Explain why a measure changed between two periods. Use it for \
    questions like \"why did revenue drop in June?\" or \"what is behind the change in \
    orders from May to June?\". It splits the change into the parts of the measure and the \
    segments that caused it, and returns how much of the change each one explains. Give \
    both periods as dates.";

const OPPORTUNITY_DESC: &str = "Find where a measure can grow. Use it for questions like \
    \"where can we grow revenue?\" or \"which segments underperform?\". For each dimension \
    of the measure's view, it compares every segment with a benchmark segment and returns \
    the segments with the largest gap, with what closing the gap is worth.";

const SENSITIVITY_DESC: &str = "List what drives a measure, strongest first. Use it for \
    questions like \"what drives revenue?\". It reads the drivers the semantic model \
    declares; it does not query data.";

const PREDICT_DESC: &str = "Estimate what a change to one or more measures does to the \
    measures built from them. Use it for questions like \"if order volume rises 10%, what \
    happens to revenue?\". Give each change as a measure and a delta. It does not query \
    data.";

/// The four metric-tree tools. Offered only when the host has a
/// `MetricTreeRunner`.
pub fn metric_tree_tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "explain_metric",
            description: EXPLAIN_METRIC_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": TARGET_DESC
                    },
                    "time_dimension": {
                        "type": "string",
                        "description": "Fully qualified time-dimension id used to partition the periods, e.g. 'orders.order_date'."
                    },
                    "current_period_start": {
                        "type": "string",
                        "description": "Inclusive start date of the period being explained (YYYY-MM-DD)."
                    },
                    "current_period_end": {
                        "type": "string",
                        "description": "Inclusive end date of the period being explained (YYYY-MM-DD)."
                    },
                    "previous_period_start": {
                        "type": "string",
                        "description": "Inclusive start date of the comparison/baseline period (YYYY-MM-DD)."
                    },
                    "previous_period_end": {
                        "type": "string",
                        "description": "Inclusive end date of the comparison/baseline period (YYYY-MM-DD)."
                    },
                    "deep": {
                        "type": ["boolean", "null"],
                        "description": "When true, run beam-search + statistical significance for higher-quality alternatives at higher query cost. Default false."
                    }
                },
                "required": [
                    "target", "time_dimension",
                    "current_period_start", "current_period_end",
                    "previous_period_start", "previous_period_end"
                ],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
        ToolDef {
            name: "find_opportunities",
            description: OPPORTUNITY_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": TARGET_DESC
                    },
                    "time_dimension": {
                        "type": "string",
                        "description": "Fully qualified time-dimension id used to bound the analysis window."
                    },
                    "period_start": {
                        "type": "string",
                        "description": "Inclusive start date of the analysis window (YYYY-MM-DD)."
                    },
                    "period_end": {
                        "type": "string",
                        "description": "Inclusive end date of the analysis window (YYYY-MM-DD)."
                    }
                },
                "required": ["target", "time_dimension", "period_start", "period_end"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
        ToolDef {
            name: "metric_sensitivity",
            description: SENSITIVITY_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "target": {
                        "type": "string",
                        "description": TARGET_DESC
                    }
                },
                "required": ["target"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
        ToolDef {
            name: "predict_impact",
            description: PREDICT_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "changes": {
                        "type": "array",
                        "description": "List of hypothetical changes to propagate. Each entry is a (measure, delta) pair.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "measure": { "type": "string" },
                                "delta": { "type": "number" }
                            },
                            "required": ["measure", "delta"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["changes"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
    ]
}

// ── Anomaly tools ────────────────────────────────────────────────────────────

const MEASURE_DESC: &str = "The measure as `view.measure`, for example \
    `orders.total_order_value`. Find it with `search` or `read` in the view files.";

const TIME_DIMENSION_DESC: &str = "The measure's time dimension as `view.dimension`, for \
    example `orders.order_date`.";

const LIST_DESC: &str = "List the anomalies already found for a measure in a period: the \
    monitors' scheduled scans and earlier `detect_anomalies` calls store them. Use it first \
    for questions like \"were there any anomalies in daily revenue in June?\" or \"is order \
    count behaving unusually?\". Give the measure, its time dimension, the grain and the \
    period as dates (`YYYY-MM-DD`, the end date included). It returns the anomalies whose \
    bucket starts in that period. An empty list means nothing was stored for that period, \
    not that the period was normal.";

const DETECT_DESC: &str = "Check a measure for anomalies now, and store what it finds. \
    Use it when `list_anomalies` returns nothing for a period you must answer about. It \
    scores every bucket from `period_start` to `period_end` against the history before \
    `period_start`, which it fetches itself, so give the period the question asks about. \
    When the history is too short, it returns a message that there is not enough data. \
    Buckets with no row at all are not scored: they come back in `missing_periods`, and \
    the answer must name them.";

const EXPLAIN_ANOMALY_DESC: &str = "Explain what caused one anomaly: which parts of the measure and \
    which segments moved, compared with the same bucket one seasonal cycle earlier. Give as \
    `anomaly_id` the `id` of an anomaly that `list_anomalies` or `detect_anomalies` returned.";

/// The three anomaly tools. Offered only when the host has both an anomaly
/// store and a `MetricTreeRunner`.
pub fn anomaly_tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "list_anomalies",
            description: LIST_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "measure": { "type": "string", "description": MEASURE_DESC },
                    "time_dimension": { "type": "string", "description": TIME_DIMENSION_DESC },
                    "granularity": {
                        "type": "string",
                        "enum": ["day", "week", "month", "quarter"],
                        "description": "Time granularity"
                    },
                    "period_start": { "type": "string", "description": "First day of the period, YYYY-MM-DD (UTC), e.g. 2024-01-01" },
                    "period_end": { "type": "string", "description": "Last day of the period, included, YYYY-MM-DD (UTC), e.g. 2024-01-31" }
                },
                "required": ["measure", "time_dimension", "granularity", "period_start", "period_end"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
        ToolDef {
            name: "detect_anomalies",
            description: DETECT_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "measure": { "type": "string", "description": MEASURE_DESC },
                    "time_dimension": { "type": "string", "description": TIME_DIMENSION_DESC },
                    "granularity": {
                        "type": "string",
                        "enum": ["day", "week", "month", "quarter"],
                        "description": "Time granularity"
                    },
                    "period_start": { "type": "string", "description": "First bucket to score, YYYY-MM-DD" },
                    "period_end": { "type": "string", "description": "Last bucket to score, YYYY-MM-DD" }
                },
                "required": ["measure", "time_dimension", "granularity", "period_start", "period_end"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
        ToolDef {
            name: "explain_anomaly",
            description: EXPLAIN_ANOMALY_DESC,
            parameters: json!({
                "type": "object",
                "properties": {
                    "anomaly_id": {
                        "type": "string",
                        "description": "UUID of the anomaly from list_anomalies or detect_anomalies"
                    }
                },
                "required": ["anomaly_id"],
                "additionalProperties": false
            }),
            strict: false,
            ..Default::default()
        },
    ]
}
