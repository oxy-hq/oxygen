//! The run drivers over the walkthrough fixture: edges used, edge sensitivity, and coded
//! business logic through the public API.

use std::collections::BTreeMap;

use oxy_decision::spec::{MetricSpec, ParameterSpec, RangeSpec, StateType};
use oxy_decision::{
    Budgets, DecisionError, DecisionSpec, EdgeSource, NoHooks, RunInput, evaluate, optimize,
};

use crate::fixtures::{
    SKU, Walkthrough, walkthrough_initial, walkthrough_inputs, walkthrough_spec,
};

/// The walkthrough with every parameter pinned to its default (a space of one candidate)
/// and its `int` state widened to `number`, so a fractional returning demand is legal.
fn pinned_walkthrough() -> DecisionSpec {
    let mut spec = walkthrough_spec();
    for p in spec.parameters.values_mut() {
        match p {
            ParameterSpec::Number {
                min, max, default, ..
            } => (*min, *max) = (*default, *default),
            ParameterSpec::Int {
                min, max, default, ..
            } => (*min, *max) = (*default, *default),
            _ => {}
        }
    }
    for ty in spec.state.values_mut() {
        if *ty == StateType::Int {
            *ty = StateType::Number;
        }
    }
    spec
}

fn input<'a>(spec: &'a DecisionSpec, module: &'a mut Walkthrough) -> RunInput<'a> {
    RunInput {
        rows: None,
        spec,
        entities: vec![SKU.to_string()],
        initial: walkthrough_initial(),
        inputs: walkthrough_inputs(),
        module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    }
}

#[test]
fn edges_used_are_listed_with_their_source() -> Result<(), DecisionError> {
    let spec = pinned_walkthrough();
    let out = optimize(input(&spec, &mut Walkthrough), false)?;
    assert_eq!(
        out.edges_used,
        [("returning".to_string(), EdgeSource::Assumed)]
    );
    // A fixed coefficient has no range to pin.
    assert!(out.edges.is_empty());
    // The walkthrough's hand-checked 60 units sold, at the defaults.
    assert_eq!(out.baseline.metrics["sold"].mean, Some(60.0));
    Ok(())
}

#[test]
fn edge_sensitivity_pins_low_and_high() -> Result<(), DecisionError> {
    let mut spec = pinned_walkthrough();
    spec.causal[0].1.coefficient = Some(RangeSpec::Range {
        low: 0.3,
        likely: 0.625,
        high: 0.8,
    });
    let out = optimize(input(&spec, &mut Walkthrough), false)?;
    assert_eq!(out.edges.len(), 1);
    let e = &out.edges[0];
    assert_eq!(e.edge, "returning");
    // 8 unmet on day 2 come back as 8 × c on day 3, all of it sold.
    let (low, high) = (e.best.at_low.unwrap(), e.best.at_high.unwrap());
    assert!(low < high, "{low} vs {high}");
    // One candidate: the best is the baseline, and its two ends are not run twice.
    assert_eq!(e.baseline, e.best);
    assert!(
        (low - 57.4).abs() < 1e-9 && (high - 61.4).abs() < 1e-9,
        "{e:?}"
    );
    Ok(())
}

#[test]
fn coded_business_logic_evaluates_through_the_public_api() -> Result<(), DecisionError> {
    let mut spec = walkthrough_spec();
    spec.business_logic = None;
    let out = evaluate(input(&spec, &mut Walkthrough), &[], false)?;
    assert_eq!(out.candidates[0].metrics["sold"].mean, Some(60.0));
    Ok(())
}

#[test]
fn a_metric_reading_an_action_no_policy_sets_is_refused() {
    let mut spec = walkthrough_spec();
    spec.business_logic = None;
    spec.metrics
        .insert("phantom".into(), MetricSpec::Sum("action.nope".into()));
    let err = evaluate(input(&spec, &mut Walkthrough), &[], false).unwrap_err();
    match err {
        DecisionError::Module(m) => assert!(m.why.contains("`nope`"), "{m}"),
        other => panic!("expected a Module error, got {other:?}"),
    }
}
