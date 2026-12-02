//! Ruling R28 (c): a `multiply` factor floors at 0, and the run counts each floored
//! row-step per edge, the same whatever the batch size and across a resume.

use super::hooks::TestHooks;
use super::*;
use crate::hooks::FLOOR_HITS_PREFIX;

/// `UNIT` with a plain linear multiply driver edge: `d × (1 − x_{t−1})`, below 0 whenever
/// yesterday's `x` passed 1.
fn floored_unit() -> DecisionSpec {
    let edge = "causal:\n  lost: { driver: outputs.x, affects: d, lag: 1, form: multiply, \
                source: assumed, coefficient: -1 }\noutputs: [x]";
    spec::parse(&UNIT.replace("outputs: [x]", edge)).unwrap()
}

#[test]
fn a_linear_multiply_driver_edge_floors_inputs_and_counts_it() -> Result<(), DecisionError> {
    let spec = floored_unit();
    let mut m = Knob::default();
    let out = evaluate(input(&spec, &mut m, &["a", "b"]), &[], true)?;
    let detail = &out.detail.as_ref().unwrap()[0];
    let lowest = (detail.steps.iter())
        .flat_map(|s| s.inputs.get("d").unwrap().iter().copied())
        .fold(f64::INFINITY, f64::min);
    assert!(lowest >= 0.0, "a multiplied input went to {lowest}");
    let hits = out.causal_floor_hits.get("lost").copied().unwrap_or(0);
    assert!(hits > 0, "{:?}", out.causal_floor_hits);
    // Counted per row-step: never more than the rows × steps after the lag.
    assert!(hits <= (20 * 2 * 11) as u64, "{hits}");
    Ok(())
}

#[test]
fn floor_counts_survive_batching_and_resume() -> Result<(), DecisionError> {
    let spec = floored_unit();
    let mut m = Knob::default();
    let whole = optimize(input(&spec, &mut m, &["a", "b"]), false)?;
    assert!(!whole.causal_floor_hits.is_empty());

    let mut m = Knob::default();
    let mut hooks = TestHooks::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    run.budgets.max_rows_per_batch = 30;
    run.hooks = &mut hooks;
    let split = optimize(run, false)?;
    assert_eq!(split.causal_floor_hits, whole.causal_floor_hits);
    let saved = (hooks.stored.values())
        .flat_map(|t| t.values().flat_map(BTreeMap::values))
        .flat_map(BTreeMap::keys)
        .any(|k| k.starts_with(FLOOR_HITS_PREFIX));
    assert!(saved, "the counts ride the saved batch totals");
    for c in split.top.iter().chain([&split.baseline]) {
        assert!(c.metrics.keys().all(|k| !k.starts_with(FLOOR_HITS_PREFIX)));
    }

    let mut m = Knob::default();
    let mut again = TestHooks {
        stored: hooks.stored.clone(),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a", "b"]);
    run.budgets.max_rows_per_batch = 30;
    run.hooks = &mut again;
    let resumed = optimize(run, false)?;
    // Only the best-vs-baseline re-score runs again: it is not saved, and its scenarios
    // are the fresh ones past the search's.
    assert!(
        m.scenarios_seen.iter().all(|&s| s >= spec.scenarios),
        "every search batch loaded: {:?}",
        m.scenarios_seen
    );
    assert_eq!(resumed, split);
    Ok(())
}

/// Ruling R29: a NaN factor (a diminishing shape of `x/at < −1`) is refused by the step
/// loop naming the input, as before the floor, rather than floored to an uncounted 0.
#[test]
fn a_nan_factor_is_refused_as_non_finite() {
    let edge = "causal:\n  lost: { driver: outputs.neg, affects: d, lag: 1, form: multiply, \
                shape: diminishing, at: 10, source: assumed, coefficient: -0.3 }\n\
                outputs: [x, neg]";
    let yaml = UNIT.replace("outputs: [x]", edge).replace(
        "business_logic: [\"x = min(d, level + act);  level += act - x\"]",
        "business_logic: [\"x = min(d, level + act);  level += act - x\", \"neg = 0 - 20\"]",
    );
    let spec = spec::parse(&yaml).unwrap();
    let mut m = Knob::default();
    match evaluate(input(&spec, &mut m, &["a"]), &[], false) {
        Err(DecisionError::NonFinite { field, t, .. }) => assert_eq!((field.as_str(), t), ("d", 1)),
        other => panic!("expected the NaN input refused, got {other:?}"),
    }
}
