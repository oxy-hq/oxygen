//! `outcome.decision`: the frozen prediction of a decision's suggestion.

use super::*;
use serde_json::json;

use crate::config::{DecisionPrediction, ParameterChange, Scale};
use crate::test_fixtures::full;

fn prediction() -> DecisionPrediction {
    DecisionPrediction {
        name: "ads_replenishment".into(),
        run_id: "907110fc-627c-49b1-9ca0-a8cea84afe2d".into(),
        candidate: 1,
        metric: "profit".into(),
        predicted: 38.0,
        predicted_low: Some(12.0),
        predicted_high: Some(61.0),
        parameters: [(
            "cover_days".to_string(),
            ParameterChange {
                from: json!(21),
                to: json!(28),
            },
        )]
        .into(),
    }
}

fn problems(d: DecisionPrediction) -> Vec<ConfigError> {
    let mut c = full();
    c.outcome.decision = Some(d);
    validate_static(&c)
        .into_iter()
        .filter(|e| matches!(e, ConfigError::DecisionPrediction { .. }))
        .collect()
}

#[test]
fn a_design_without_a_decision_serializes_and_hashes_as_before() {
    let v = serde_json::to_value(full()).unwrap();
    assert!(v["outcome"].get("decision").is_none());
}

#[test]
fn a_well_formed_prediction_passes_and_round_trips() {
    assert_eq!(problems(prediction()), vec![]);
    let mut c = full();
    c.outcome.decision = Some(prediction());
    let back: ExperimentConfig = serde_json::from_value(serde_json::to_value(&c).unwrap()).unwrap();
    assert_eq!(back.outcome.decision, Some(prediction()));
}

#[test]
fn the_baseline_is_not_a_candidate_to_test() {
    let d = DecisionPrediction {
        candidate: 0,
        ..prediction()
    };
    let p = problems(d);
    assert_eq!(p.len(), 1);
    assert!(
        p[0].to_string()
            .starts_with("outcome.decision.candidate is 0")
    );
}

#[test]
fn a_non_finite_prediction_or_an_unbracketing_range_is_refused() {
    let nan = DecisionPrediction {
        predicted: f64::NAN,
        predicted_low: None,
        predicted_high: None,
        ..prediction()
    };
    assert_eq!(problems(nan).len(), 1);
    let outside = DecisionPrediction {
        predicted_low: Some(40.0),
        ..prediction()
    };
    assert_eq!(problems(outside).len(), 1);
    let half = DecisionPrediction {
        predicted_high: None,
        ..prediction()
    };
    assert_eq!(problems(half).len(), 1);
}

#[test]
fn a_prediction_in_units_is_refused_on_a_share_outcome() {
    let mut c = full();
    c.outcome.decision = Some(prediction());
    c.outcome.scale = Scale::Proportional;
    assert!(
        validate_static(&c)
            .iter()
            .any(|e| e.to_string().contains("outcome.scale: proportional"))
    );
}

#[test]
fn an_unknown_key_under_decision_is_refused_at_parse() {
    let mut v = serde_json::to_value(full()).unwrap();
    v["outcome"]["decision"] = serde_json::json!({
        "name": "d", "run_id": "r", "candidate": 1, "metric": "m", "predicted": 1.0, "typo": 2
    });
    assert!(serde_json::from_value::<ExperimentConfig>(v).is_err());
}

#[test]
fn a_frozen_parameter_must_be_an_applicable_change() {
    let with = |from: serde_json::Value, to: serde_json::Value| {
        let mut d = prediction();
        d.parameters
            .insert("spend_scale".into(), ParameterChange { from, to });
        problems(d)
    };
    assert_eq!(with(json!(1.0), json!(0.85)), vec![]);
    assert_eq!(with(json!("off"), json!(true)), vec![]);
    let same = with(json!(1.0), json!(1.0));
    assert_eq!(same.len(), 1);
    assert!(
        same[0]
            .to_string()
            .starts_with("outcome.decision.parameters.spend_scale")
    );
    assert_eq!(with(json!(null), json!(1.0)).len(), 1);
    assert_eq!(with(json!(1.0), json!([1, 2])).len(), 1);
}

#[test]
fn a_flip_applies_the_candidates_values_on_and_the_live_ones_off() {
    let d = prediction();
    assert_eq!(d.parameters_for(true).unwrap()["cover_days"], &json!(28));
    assert_eq!(d.parameters_for(false).unwrap()["cover_days"], &json!(21));
    let none = DecisionPrediction {
        parameters: Default::default(),
        ..prediction()
    };
    assert!(none.parameters_for(true).is_none());
    let v = serde_json::to_value(&none).unwrap();
    assert!(v.get("parameters").is_none());
}

#[test]
fn a_per_unit_prediction_is_refused_on_a_group_design() {
    let mut c = full();
    c.outcome.decision = Some(prediction());
    c.assign_by = Some("store.region".into());
    assert!(validate_static(&c).iter().any(|e| {
        e.to_string()
            .contains("assign_by reads the effect per group-period")
    }));
}
