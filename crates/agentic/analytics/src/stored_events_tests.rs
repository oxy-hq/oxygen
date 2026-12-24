//! Every event type a run can have stored still replays.
//!
//! `agentic_run_events` keeps the rows of runs from before the react loop, and
//! opening an old thread replays them. Nothing emits many of these any more,
//! which makes them look dead: they are not. Each row below is written as it is
//! stored, so renaming a variant or a field fails here, and so does removing
//! one. Do not edit a row to make a change pass.

use std::collections::BTreeSet;

use agentic_core::CoreEvent;
use agentic_core::event_registry::EventRegistry;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::AnalyticsEvent;

/// A stored row and the event types a client is sent for it.
type Row = (&'static str, Value, &'static [&'static str]);

/// The tags `E` accepts, from serde's own "expected one of" list.
fn known_tags<E: DeserializeOwned>() -> BTreeSet<String> {
    let Err(err) = serde_json::from_value::<E>(json!({"event_type": "no such event"})) else {
        panic!("an unknown tag decoded");
    };
    let message = err.to_string();
    let listed = message.split("expected one of").nth(1).expect(&message);
    listed
        .split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect()
}

/// Replays `rows` in order through the stream a client reads.
fn assert_rows_replay<E: DeserializeOwned>(rows: &[Row]) {
    let covered: BTreeSet<String> = rows.iter().map(|r| r.0.to_string()).collect();
    assert_eq!(covered, known_tags::<E>(), "one stored row per event type");

    let mut registry = EventRegistry::new();
    registry.register("analytics", crate::event_handler());
    let mut stream = registry.stream_processor("analytics");
    for (event_type, payload, expected) in rows {
        let mut tagged = payload.clone();
        tagged["event_type"] = json!(event_type);
        if let Err(err) = serde_json::from_value::<E>(tagged) {
            panic!("a stored {event_type} row no longer reads: {err}");
        }
        let sent = stream.process(event_type, payload);
        let sent: Vec<&str> = sent.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(&sent, expected, "{event_type}");
    }
}

#[test]
fn every_stored_core_event_still_replays() {
    let rows: Vec<Row> = [stage_rows(), model_rows(), lifecycle_rows()].concat();
    assert_rows_replay::<CoreEvent>(&rows);
}

#[test]
fn every_stored_analytics_event_still_replays() {
    let rows: Vec<Row> = [planning_rows(), result_rows(), subrun_rows()].concat();
    assert_rows_replay::<AnalyticsEvent>(&rows);
}

fn stage_rows() -> Vec<Row> {
    vec![
        (
            "state_enter",
            json!({"state": "clarifying", "revision": 0, "trace_id": "t"}),
            &["step_start"],
        ),
        (
            "state_exit",
            json!({"state": "clarifying", "outcome": "backtracked", "trace_id": "t"}),
            &["step_end"],
        ),
        (
            "back_edge",
            json!({"from": "solving", "to": "specifying", "reason": "r", "trace_id": "t"}),
            &[],
        ),
        ("validation_pass", json!({"state": "solving"}), &[]),
        (
            "validation_fail",
            json!({"state": "solving", "errors": ["no such column"]}),
            &[],
        ),
        (
            "fan_out",
            json!({"spec_count": 1, "trace_id": "t"}),
            &["fan_out_start"],
        ),
        (
            "sub_spec_start",
            json!({"index": 0, "total": 1, "trace_id": "t"}),
            &["sub_spec_start"],
        ),
        (
            "sub_spec_end",
            json!({"index": 0, "trace_id": "t"}),
            &["sub_spec_end", "fan_out_end"],
        ),
    ]
}

fn model_rows() -> Vec<Row> {
    vec![
        (
            "llm_start",
            json!({"state": "solving", "prompt_tokens": 120, "sub_spec_index": 0}),
            &[],
        ),
        ("llm_token", json!({"token": "rev"}), &["text_delta"]),
        // A row from before `input_tokens` and prompt caching were recorded.
        (
            "llm_end",
            json!({"state": "solving", "output_tokens": 9, "duration_ms": 5, "model": "m"}),
            &["llm_usage"],
        ),
        (
            "thinking_start",
            json!({"state": "solving"}),
            &["thinking_start"],
        ),
        (
            "thinking_token",
            json!({"token": "hmm"}),
            &["thinking_token"],
        ),
        (
            "thinking_end",
            json!({"state": "solving"}),
            &["thinking_end"],
        ),
        (
            "tool_call",
            json!({"name": "no_such_tool", "input": "{}"}),
            &["tool_call"],
        ),
        (
            "tool_result",
            json!({"name": "no_such_tool", "output": "{}", "duration_ms": 3}),
            &["tool_result"],
        ),
    ]
}

fn lifecycle_rows() -> Vec<Row> {
    vec![
        (
            "awaiting_input",
            json!({
                "questions": [{"prompt": "Which year?", "suggestions": ["2025"]}],
                "from_state": "clarifying", "trace_id": "t"
            }),
            &["awaiting_input"],
        ),
        (
            "input_resolved",
            json!({"answer": "2025", "trace_id": "t"}),
            &["input_resolved"],
        ),
        (
            "delegation_started",
            json!({"child_task_id": "c", "target": "agent:a", "request": "r", "trace_id": "t"}),
            &[],
        ),
        (
            "delegation_event",
            json!({"child_task_id": "c", "inner_event_type": "step_start", "inner_payload": {}}),
            &[],
        ),
        (
            "delegation_completed",
            json!({"child_task_id": "c", "success": true, "answer": "a", "trace_id": "t"}),
            &[],
        ),
        (
            "error",
            json!({"message": "m", "trace_id": "t"}),
            &["error"],
        ),
        ("done", json!({"trace_id": "t"}), &["done"]),
    ]
}

fn planning_rows() -> Vec<Row> {
    let filter = json!({"member": "orders.status", "operator": "equals", "values": ["paid"]});
    let time = json!({"dimension": "orders.day", "granularity": "month", "date_range": null});
    vec![
        (
            "runtime_selected",
            json!({"runtime": "react"}),
            &["runtime_selected"],
        ),
        (
            "schema_resolved",
            json!({"tables": ["orders"]}),
            &["schema_resolved"],
        ),
        (
            "triage_completed",
            json!({
                "summary": "s", "question_type": "Trend", "confidence": 0.5, "ambiguities": []
            }),
            &["triage_completed"],
        ),
        (
            "semantic_shortcut_attempted",
            json!({
                "measures": ["orders.revenue"], "dimensions": [], "filters": [filter],
                "time_dimensions": [time], "confidence": 0.5
            }),
            &["semantic_shortcut_attempted"],
        ),
        (
            "semantic_shortcut_resolved",
            json!({"sql": "SELECT 1"}),
            &["semantic_shortcut_resolved"],
        ),
        // `selected_procedure` is the field's old name.
        (
            "intent_clarified",
            json!({
                "question_type": "Trend", "metrics": ["revenue"], "dimensions": [],
                "filters": [], "selected_procedure": "a.procedure.yml"
            }),
            &["intent_clarified"],
        ),
        (
            "spec_resolved",
            json!({
                "resolved_metrics": ["SUM(o.amount)"], "resolved_tables": ["orders"],
                "join_path": [["orders", "customers", "customer_id"]],
                "result_shape": "Scalar", "assumptions": [], "solution_source": "Llm"
            }),
            &["spec_resolved"],
        ),
        (
            "analytics_validation_failed",
            json!({"state": "specifying", "reason": "r", "model_response": "m"}),
            &["analytics_validation_failed"],
        ),
    ]
}

fn result_rows() -> Vec<Row> {
    let query = json!({
        "query": "SELECT 1", "row_count": 1, "duration_ms": 4, "success": true, "error": null,
        "columns": ["n"], "rows": [[1]], "source": "verified_sql", "is_preagg": false,
        "semantic_query": {"measures": ["orders.revenue"], "limit": null}
    });
    let config = json!({
        "chart_type": "bar_chart", "x": "month", "y": "n", "series": null, "name": null,
        "value": null, "title": null, "x_axis_label": null, "y_axis_label": null
    });
    vec![
        (
            "query_generated",
            json!({"sql": "SELECT 1", "sub_spec_index": 0}),
            &["query_generated"],
        ),
        ("query_executed", query, &["query_executed"]),
        (
            "execution_failed",
            json!({"query": "SELECT 1", "error": "e", "source": "Llm", "will_retry": true}),
            &["execution_failed"],
        ),
        (
            "chart_rendered",
            json!({"config": config, "columns": ["month", "n"], "rows": [["Jan", 1]]}),
            &["chart_rendered"],
        ),
        (
            "answer_result",
            json!({"result_id": "r1", "sql": "SELECT 1"}),
            &["answer_result"],
        ),
        (
            "result_table",
            json!({
                "result_id": "r1", "columns": ["n"], "column_kinds": ["number"],
                "rows": [[1]], "row_count": 1, "truncated": false
            }),
            &["result_table"],
        ),
        (
            "result_chart",
            json!({"result_id": "r1", "kind": "bar", "x": "month", "y": ["n"], "rows": []}),
            &["result_chart"],
        ),
    ]
}

fn subrun_rows() -> Vec<Row> {
    let steps = json!([{"name": "load", "task_type": "execute_sql"}]);
    vec![
        (
            "subrun_started",
            json!({"subrun_name": "daily", "steps": steps}),
            &["subrun_started"],
        ),
        (
            "subrun_step_started",
            json!({"step": "load"}),
            &["subrun_step_started"],
        ),
        (
            "subrun_step_completed",
            json!({"step": "load", "success": true}),
            &["subrun_step_completed"],
        ),
        (
            "subrun_completed",
            json!({"subrun_name": "daily", "success": false, "error": "e"}),
            &["subrun_completed"],
        ),
    ]
}
