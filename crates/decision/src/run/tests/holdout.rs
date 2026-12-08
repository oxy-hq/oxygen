//! The best-vs-baseline test runs on scenarios the search never saw (review finding 1).

use super::*;

/// `act` is noise drawn per knob value, entity and scenario: every knob has the same
/// expected `x`, so any candidate that "beats" the baseline on the search's scenarios
/// does so by luck the search selected for.
struct Lucky;

impl Module for Lucky {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        let act = (0..knob.len())
            .map(|r| {
                let (_, s, e) = b.shape.parts(r);
                let label = format!(
                    "lucky/{}/{}/{}/{}",
                    knob[r], b.t, b.entities[e], b.scenarios[s]
                );
                10.0 * Rng::stream(3, &label).uniform()
            })
            .collect();
        let mut f = Frame::new(knob.len());
        f.insert("act", act).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Knob::default().business_logic(export, b)
    }
}

#[test]
fn the_best_is_compared_on_fresh_scenarios_not_the_ones_it_was_picked_on()
-> Result<(), DecisionError> {
    let mut spec = unit();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    let mut lucky = Lucky;
    run.module = &mut lucky;
    let r = optimize(run, false)?;
    let best = &r.top[0];
    assert_ne!(best.candidate, r.baseline.candidate, "a lucky knob wins");
    let picked_on = best.metrics["m"].mean.unwrap() - r.baseline.metrics["m"].mean.unwrap();
    assert!(picked_on > 0.0, "{picked_on}");
    let diff = &best.vs_baseline[0];
    assert_eq!(diff.n_pairs, 20, "every fresh scenario");
    let fresh = diff.mean_diff.unwrap();
    assert!(
        (fresh - picked_on).abs() > 1e-9,
        "compared on the selection scenarios: {fresh} == {picked_on}"
    );
    // Same run, same answer: the fresh scenarios are fixed by the seed.
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    let mut lucky = Lucky;
    run.module = &mut lucky;
    assert_eq!(optimize(run, false)?, r);
    Ok(())
}

/// `act` is the knob on the search's scenarios and `100` on every later one: what the
/// search picked on meets `p95(m) <= 500` (at most `12 · 7 = 84`), the holdout does not
/// (`12 · 100 = 1200`).
struct Drifts;

impl Module for Drifts {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        let act = (0..knob.len())
            .map(|r| {
                let (_, s, _) = b.shape.parts(r);
                if b.scenarios[s] < 20 { knob[r] } else { 100.0 }
            })
            .collect();
        let mut f = Frame::new(knob.len());
        f.insert("act", act).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Knob::default().business_logic(export, b)
    }
}

/// DE-04: the holdout re-score is reported beside the search's score, and a top candidate
/// that meets a constraint on the search's scenarios but breaks it on the holdout says so.
#[test]
fn a_top_candidate_infeasible_on_the_holdout_is_flagged() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    spec.constraints = vec!["p95(m) <= 500".into()];
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    let mut drifts = Drifts;
    run.module = &mut drifts;
    let r = optimize(run, false)?;
    assert!(!r.top.is_empty());
    for top in &r.top {
        assert!(top.score.feasible, "feasible on the search's scenarios");
        let holdout = top.holdout.as_ref().expect("re-scored on the holdout");
        assert!(!holdout.feasible);
        let v = &holdout.violations[0];
        assert_eq!(v.constraint, "p95(m) <= 500");
        assert_eq!((v.lhs, v.rhs), (Some(1200.0), Some(500.0)));
        assert_eq!(v.margin, Some(700.0));
        assert_eq!(holdout.value, Some(1200.0), "p50(m) on the holdout");
        assert!(top.holdout_infeasible);
    }
    let baseline = r.baseline.holdout.as_ref().expect("the baseline too");
    assert!(!baseline.feasible);
    assert!(
        !r.baseline.holdout_infeasible,
        "the flag is the top's alone"
    );
    Ok(())
}

/// A top candidate that meets every constraint on the holdout too is not flagged, and its
/// holdout score is the fresh scenarios' own.
#[test]
fn a_top_candidate_feasible_on_the_holdout_is_not_flagged() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    spec.constraints = vec!["p95(m) <= 5000".into()];
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    let mut drifts = Drifts;
    run.module = &mut drifts;
    let r = optimize(run, false)?;
    let top = &r.top[0];
    let holdout = top.holdout.as_ref().expect("re-scored on the holdout");
    assert!(holdout.feasible);
    assert_eq!(holdout.value, Some(1200.0));
    assert_ne!(holdout.value, top.score.value, "not the search's score");
    assert!(!top.holdout_infeasible);
    Ok(())
}
