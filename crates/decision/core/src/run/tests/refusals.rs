//! What a run refuses up front, before the module is called.

use super::*;

#[test]
fn zero_entities_are_refused() {
    let spec = unit();
    let mut m = Knob::default();
    let err = optimize(input(&spec, &mut m, &[]), false).unwrap_err();
    assert!(matches!(err, DecisionError::NoEntities), "{err:?}");
    let err = evaluate(input(&spec, &mut m, &[]), &[], false).unwrap_err();
    assert!(matches!(err, DecisionError::NoEntities), "{err:?}");
    assert_eq!(m.calls, 0);
}

#[test]
fn over_budget_is_refused_with_the_numbers() {
    let spec = unit();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.budgets.max_cells = 1000;
    match optimize(run, false).unwrap_err() {
        DecisionError::OverBudget {
            entities,
            scenarios,
            steps,
            candidates,
            cells,
            max_cells,
        } => assert_eq!(
            (entities, scenarios, steps, candidates, cells, max_cells),
            // 7 knob levels on a grid, plus the baseline and top 5 re-scored on fresh
            // scenarios: 1 × 20 × 12 × 13.
            (1, 20, 12, 13, 3120, 1000)
        ),
        other => panic!("expected OverBudget, got {other:?}"),
    }
    let mut run = input(&spec, &mut m, &["a", "b"]);
    run.budgets.max_cells = 1000;
    let two = [
        Candidate::from([("knob".to_string(), 1.0)]),
        Candidate::from([("knob".to_string(), 2.0)]),
    ];
    let err = evaluate(run, &two, false).unwrap_err();
    // The baseline plus two: 2 entities × 20 × 12 × 3.
    assert!(
        matches!(
            err,
            DecisionError::OverBudget {
                candidates: 3,
                cells: 1440,
                ..
            }
        ),
        "{err:?}"
    );
    assert_eq!(m.calls, 0, "refused before the module is called");
}

#[test]
fn an_explicit_grid_over_budget_is_refused() {
    let mut spec = unit();
    spec.search.method = SearchMethod::Grid;
    spec.search.budget = 5;
    let mut m = Knob::default();
    let p = problems(optimize(input(&spec, &mut m, &["a"]), false).unwrap_err());
    assert!(
        p.iter().any(|p| p.contains('7') && p.contains('5')),
        "{p:?}"
    );
    assert_eq!(m.calls, 0);
}

#[test]
fn unknown_current_and_candidate_names_are_refused() {
    let spec = unit();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.current = Some(Candidate::from([("knobb".to_string(), 2.0)]));
    let p = problems(optimize(run, false).unwrap_err());
    assert!(p.iter().any(|p| p.contains("knobb")), "{p:?}");
    let bad = [Candidate::from([("nope".to_string(), 2.0)])];
    let p = problems(evaluate(input(&spec, &mut m, &["a"]), &bad, false).unwrap_err());
    assert!(p.iter().any(|p| p.contains("nope")), "{p:?}");
    let nan = [Candidate::from([("knob".to_string(), f64::NAN)])];
    let p = problems(evaluate(input(&spec, &mut m, &["a"]), &nan, false).unwrap_err());
    assert!(p.iter().any(|p| p.contains("knob")), "{p:?}");
    assert_eq!(m.calls, 0);
}

#[test]
fn inputs_must_match_the_spec() {
    let spec = unit();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    let noise = run.inputs.remove("d").unwrap();
    run.inputs.insert("e".into(), noise);
    let p = problems(optimize(run, false).unwrap_err());
    assert!(p.iter().any(|p| p.contains("`d`")), "{p:?}");
    assert!(p.iter().any(|p| p.contains("`e`")), "{p:?}");
    let p = problems(optimize(input(&spec, &mut m, &["a", "a"]), false).unwrap_err());
    assert!(p.iter().any(|p| p.contains("`a`")), "{p:?}");
    assert_eq!(m.calls, 0);
}

/// Under declared logic too, an action edge may name any action a policy sets (design
/// §4.4b); one no policy sets is a module error at step 0, after the policies ran.
#[test]
fn an_action_edge_naming_no_policy_action_is_a_module_error() {
    let mut spec = unit();
    let edge = spec::parse(&UNIT.replace(
        "outputs: [x]",
        "causal: { lift: { action: knob, affects: d, source: assumed, coefficient: 0.1 } }\noutputs: [x]",
    ))
    .unwrap()
    .causal;
    spec.causal = edge;
    spec.causal[0].1.action = Some("ghost".into());
    let mut m = Knob::default();
    match optimize(input(&spec, &mut m, &["a"]), false).unwrap_err() {
        DecisionError::Module(e) => {
            assert!(e.why.contains("`ghost`") && e.why.contains("`lift`"), "{e}");
            assert_eq!(e.t, 0);
        }
        other => panic!("expected a Module error, got {other:?}"),
    }
    // An action field the policies set drives the edge.
    spec.causal[0].1.action = Some("act".into());
    optimize(input(&spec, &mut m, &["a"]), false).unwrap();
}

/// The unit spec with an assumed edge whose coefficient is a range, so `optimize` re-runs
/// the best candidate with it pinned low and high.
pub(super) fn with_ranged_edge() -> DecisionSpec {
    spec::parse(&UNIT.replace(
        "outputs: [x]",
        "causal:\n  lift: { action: knob, affects: d, source: assumed, \
         coefficient: { low: 0.0, likely: 0.1, high: 0.2 } }\noutputs: [x]",
    ))
    .unwrap()
}

/// Four sensitivity re-runs per ranged edge (the best and the baseline, each pinned low and
/// high), on every scenario, count toward the budget: two more per edge than phase 1 counted.
#[test]
fn budget_counts_baseline_edge_reruns() {
    let spec = with_ranged_edge();
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    // The search alone, 1 × 20 × 12 × 7 = 1680, fits; with the 4 re-runs and the baseline
    // and top 5 (of 7) re-scored on fresh scenarios, × 17 = 4080 does not (phase 1's 2
    // re-runs made it × 9 = 2160).
    run.budgets.max_cells = 2000;
    match optimize(run, false).unwrap_err() {
        DecisionError::OverBudget {
            candidates,
            cells,
            max_cells,
            ..
        } => assert_eq!((candidates, cells, max_cells), (17, 4080, 2000)),
        other => panic!("expected OverBudget, got {other:?}"),
    }
    assert_eq!(m.calls, 0, "refused before the module is called");
}

/// A cell count past `u64::MAX` is refused even when the budget is `u64::MAX`. A spec past
/// the 5000-step horizon is refused by validation (B12′), so the count overflows here on the
/// most scenarios over the longest horizon for an overflowing candidate count.
#[test]
fn an_overflowing_cell_count_is_refused_at_any_budget() {
    let mut spec = unit();
    spec.horizon.length = crate::spec::MAX_HORIZON;
    spec.scenarios = u32::MAX;
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.budgets.max_cells = u64::MAX;
    let err = super::super::prepare::check_budget(&run, u64::MAX / 2).unwrap_err();
    assert!(
        matches!(
            err,
            DecisionError::OverBudget {
                cells: u64::MAX,
                max_cells: u64::MAX,
                ..
            }
        ),
        "{err:?}"
    );
    let mut wide = unit();
    wide.horizon.length = usize::MAX;
    let mut m = Knob::default();
    let err = optimize(input(&wide, &mut m, &["a"]), false).unwrap_err();
    assert!(err.to_string().contains("horizon.length"), "{err}");
    assert_eq!(m.calls, 0);
}

/// A spec built in Rust skips `parse`; the run re-validates it, refusing what parse would.
#[test]
fn a_hand_built_spec_is_validated_like_a_parsed_one() {
    let mut no_scenarios = unit();
    no_scenarios.scenarios = 0;
    let mut no_steps = unit();
    no_steps.horizon.length = 0;
    for (spec, why) in [(no_scenarios, "scenarios"), (no_steps, "horizon.length")] {
        let mut m = Knob::default();
        let p = problems(optimize(input(&spec, &mut m, &["a"]), false).unwrap_err());
        assert!(p.iter().any(|p| p.contains(why)), "{p:?}");
        let p = problems(evaluate(input(&spec, &mut m, &["a"]), &[], true).unwrap_err());
        assert!(p.iter().any(|p| p.contains(why)), "{p:?}");
        assert_eq!(m.calls, 0);
    }
}
