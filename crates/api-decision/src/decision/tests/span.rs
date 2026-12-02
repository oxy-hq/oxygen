//! A run's span: what its metric totals sum over — the entities it simulated (pinned on its
//! first start) and the horizon steps of the spec it ran — so a per-unit-period reading of a
//! total needs no one to type the counts.

use serde_json::json;

use super::super::span::{RunSpan, span_of};

fn run_with(entities: Option<serde_json::Value>, mode: &str) -> entity::decision_runs::Model {
    entity::decision_runs::Model {
        entities,
        mode: mode.into(),
        ..super::detail_reach::run()
    }
}

#[test]
fn decision_span_counts_the_pinned_entities_over_the_specs_horizon() {
    let run = run_with(Some(json!(["SKU-1", "SKU-2", "SKU-3"])), "optimize");
    assert_eq!(
        span_of(&run, &super::spec()),
        Some(RunSpan {
            entities: Some(3),
            entity_key: "sku".into(),
            periods: 12,
            step: "day",
        })
    );
}

#[test]
fn decision_span_is_unknown_before_the_run_pins_its_entities() {
    assert_eq!(span_of(&run_with(None, "optimize"), &super::spec()), None);
    let unreadable = run_with(Some(json!({ "not": "a list" })), "optimize");
    assert_eq!(span_of(&unreadable, &super::spec()), None);
}

/// A backtest replays a window, not the spec's horizon, so the spec's length would lie.
#[test]
fn decision_span_is_unknown_for_a_backtest() {
    let run = run_with(Some(json!(["SKU-1"])), "backtest");
    assert_eq!(span_of(&run, &super::spec()), None);
}
