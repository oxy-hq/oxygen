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

/// `act` is the knob on the search's scenarios. On every later one it is `100` for a knob
/// at or above `from`, else the knob: a top candidate there meets `p95(m) <= 500` on what
/// the search picked on (at most `12 · 7 = 84`), and breaks it on the holdout
/// (`12 · 100 = 1200`).
struct Drifts {
    from: f64,
}

impl Module for Drifts {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        let act = (0..knob.len())
            .map(|r| {
                let (_, s, _) = b.shape.parts(r);
                match b.scenarios[s] >= 20 && knob[r] >= self.from {
                    true => 100.0,
                    false => knob[r],
                }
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

fn drifting(
    constraint: &str,
    from: f64,
    keep_detail: bool,
) -> Result<OptimizeResult, DecisionError> {
    // A ranged edge, for the sensitivity around the best; `x` never reads `d`.
    let mut spec = super::refusals::with_ranged_edge();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    spec.constraints = vec![constraint.into()];
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    let mut drifts = Drifts { from };
    run.module = &mut drifts;
    optimize(run, keep_detail)
}

fn knob(c: &CandidateResult) -> f64 {
    c.candidate["knob"]
}

/// DE-04: a candidate the search ranked top that meets a constraint on its own scenarios
/// but breaks it on the holdout is demoted to `infeasible`, with its holdout score and the
/// flag; `top`, and so the suggestion, is the holdout-feasible rest, best first.
#[test]
fn a_top_candidate_infeasible_on_the_holdout_is_demoted() -> Result<(), DecisionError> {
    let r = drifting("p95(m) <= 500", 5.0, true)?;
    // The search's top 5 are knobs 7..3; 7, 6 and 5 break on the holdout.
    let kept: Vec<f64> = r.top.iter().map(knob).collect();
    assert_eq!(kept, [4.0, 3.0], "the holdout-feasible top, best first");
    for top in &r.top {
        assert!(top.holdout.as_ref().is_some_and(|h| h.feasible));
        assert!(!top.holdout_infeasible);
    }
    let demoted: Vec<f64> = (r.infeasible.iter())
        .take_while(|c| c.holdout_infeasible)
        .map(knob)
        .collect();
    assert_eq!(
        demoted,
        [7.0, 6.0, 5.0],
        "first among the infeasible, in rank order"
    );
    let first = &r.infeasible[0];
    assert!(first.score.feasible, "feasible on the search's scenarios");
    let holdout = first.holdout.as_ref().expect("its holdout score stays");
    assert!(!holdout.feasible);
    let v = &holdout.violations[0];
    assert_eq!(v.constraint, "p95(m) <= 500");
    assert_eq!(
        (v.lhs, v.rhs, v.margin),
        (Some(1200.0), Some(500.0), Some(700.0))
    );
    assert_eq!(holdout.value, Some(1200.0), "p50(m) on the holdout");
    assert_eq!(
        first.vs_baseline[0].n_pairs, 20,
        "its holdout test stays too"
    );
    assert!(
        r.baseline.holdout.is_some(),
        "the baseline is re-scored too"
    );
    assert!(!r.baseline.holdout_infeasible);
    // Detail is the baseline and the top that stayed: its candidate numbers are the stored
    // ordinals.
    let shown: std::collections::BTreeSet<usize> = r
        .detail
        .as_ref()
        .unwrap()
        .iter()
        .map(|d| d.candidate)
        .collect();
    assert_eq!(shown, (0..=r.top.len()).collect());
    // Sensitivity is around the best candidate that stayed: knob 4's p50(m) is 12 · 4.
    assert_eq!(r.edges[0].best.at_low, Some(48.0), "{:?}", r.edges);
    Ok(())
}

/// When every top candidate breaks on the holdout, `top` is empty (nothing is suggested)
/// and they lead the infeasible, best ranked first.
#[test]
fn every_top_candidate_infeasible_on_the_holdout_leaves_no_top() -> Result<(), DecisionError> {
    let r = drifting("p95(m) <= 500", 1.0, false)?;
    assert!(r.top.is_empty());
    let demoted: Vec<f64> = (r.infeasible.iter())
        .take_while(|c| c.holdout_infeasible)
        .map(knob)
        .collect();
    assert_eq!(demoted, [7.0, 6.0, 5.0, 4.0, 3.0]);
    Ok(())
}

/// A top candidate that meets every constraint on the holdout too stays, unflagged, and
/// its holdout score is the fresh scenarios' own.
#[test]
fn a_top_candidate_feasible_on_the_holdout_stays() -> Result<(), DecisionError> {
    let r = drifting("p95(m) <= 5000", 1.0, false)?;
    let top = &r.top[0];
    assert_eq!(knob(top), 7.0);
    let holdout = top.holdout.as_ref().expect("re-scored on the holdout");
    assert!(holdout.feasible);
    assert_eq!(holdout.value, Some(1200.0));
    assert_ne!(holdout.value, top.score.value, "not the search's score");
    assert!(!top.holdout_infeasible);
    assert_eq!(r.top.len(), 5);
    Ok(())
}

/// The top's paired tests on the holdout are one family, top × metrics (DE-28): each
/// tested diff carries the Holm-adjusted p-value over all of them, beside its raw one.
#[test]
fn the_tops_p_values_are_holm_adjusted_over_every_top_candidate_and_metric()
-> Result<(), DecisionError> {
    let two_metrics = UNIT.replace(
        r#"metrics: { m: { sum: "x" } }"#,
        r#"metrics: { m: { sum: "x" }, n: { count_steps: "x > 5" } }"#,
    );
    let mut spec = spec::parse(&two_metrics).unwrap();
    spec.business_logic = Some(vec!["x = act".to_string()]);
    spec.search.top_k = 3;
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a", "b"]);
    let mut lucky = Lucky;
    run.module = &mut lucky;
    let r = optimize(run, false)?;
    let family: Vec<&MetricDiff> = (r.top.iter())
        .chain(r.infeasible.iter().filter(|c| c.holdout_infeasible))
        .flat_map(|c| &c.vs_baseline)
        .collect();
    let tested: Vec<(&MetricDiff, f64)> = (family.iter())
        .filter_map(|d| match &d.inference {
            oxy_simulation::race::Inference::Tested(t) => Some((*d, t.p_value)),
            _ => None,
        })
        .collect();
    assert!(
        tested.len() >= 4,
        "two metrics over at least two top: {}",
        tested.len()
    );
    let raw: Vec<f64> = tested.iter().map(|t| t.1).collect();
    let want = crate::compare::holm(&raw);
    for ((d, p), w) in tested.iter().zip(&want) {
        assert_eq!(d.p_adjusted, Some(*w), "{}", d.metric);
        assert!(*w >= *p);
    }
    assert!(
        (family.iter())
            .filter(|d| !matches!(d.inference, oxy_simulation::race::Inference::Tested(_)))
            .all(|d| d.p_adjusted.is_none())
    );
    // Not in the family: the baseline, and candidates infeasible on the search's own
    // scenarios, whose comparison is in-sample.
    assert!(
        r.baseline
            .vs_baseline
            .iter()
            .all(|d| d.p_adjusted.is_none())
    );
    Ok(())
}
