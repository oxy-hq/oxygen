use std::collections::BTreeMap;

use super::*;
use crate::Rng;
use crate::frame::Frame;
use crate::hooks::NoHooks;
use crate::inputs::{InputError, InputSource};
use crate::module::{BusinessLogicBatch, BusinessLogicOut, ModuleError, PolicyBatch};
use crate::spec::{self, RangeSpec, SearchMethod};

mod base_inputs;
mod detail;
mod floor;
mod held;
mod holdout;
mod hooks;
mod levels;
mod measures;
mod per_entity;
mod refusals;

const UNIT: &str = r#"
name: unit
module: functions/unit.decision.ts
entities: { topic: t, key: k }
horizon: { step: day, length: 12 }
scenarios: 20
seed: 3
inputs: { d: { source: custom } }
state: { level: number }
policies: [{ export: p }]
parameters: { knob: { type: int, min: 1, max: 7, default: 3 } }
outputs: [x]
business_logic: ["x = min(d, level + act);  level += act - x"]
metrics: { m: { sum: "x" } }
goal: { maximize: "p50(m)" }
"#;

fn unit() -> DecisionSpec {
    spec::parse(UNIT).unwrap()
}

/// `act = knob` every step (not a number where `knob` is `poison`); counts its calls.
#[derive(Default)]
struct Knob {
    calls: usize,
    poison: Option<f64>,
    /// Also set action `extra`, on the first `n` calls only.
    extra_for: usize,
    /// Add 0, 1 or 2 to `act`, drawn per row from its entity and scenario's module stream.
    noisy: bool,
    /// Every scenario id a policy call was handed.
    scenarios_seen: std::collections::BTreeSet<u32>,
}

impl Module for Knob {
    fn policy(&mut self, _: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        self.calls += 1;
        self.scenarios_seen.extend(b.scenarios.iter().copied());
        let mut knob: Vec<f64> = (b.parameters.get("knob").unwrap().iter())
            .map(|&k| if Some(k) == self.poison { f64::NAN } else { k })
            .collect();
        if self.noisy {
            for (r, k) in knob.iter_mut().enumerate() {
                let (_, s, e) = b.shape.parts(r);
                let mut rng =
                    crate::seed::module_stream(3, "p", b.t, &b.entities[e], b.scenarios[s]);
                *k += (3.0 * rng.uniform()).floor();
            }
        }
        let mut f = Frame::new(knob.len());
        if self.calls <= self.extra_for {
            f.insert("extra", vec![0.0; knob.len()]).unwrap();
        }
        f.insert("act", knob).unwrap();
        Ok(f)
    }

    fn business_logic(
        &mut self,
        export: &str,
        b: &BusinessLogicBatch<'_>,
    ) -> Result<BusinessLogicOut, ModuleError> {
        Err(ModuleError {
            export: export.into(),
            t: b.t,
            why: "declared only".into(),
            row: None,
        })
    }
}

/// Uniform noise in `[0, 10)` from the stream the engine hands it.
struct Noise;

impl InputSource for Noise {
    fn path(
        &self,
        _: &str,
        _: &str,
        _: u32,
        rng: &mut Rng,
        steps: usize,
    ) -> Result<Vec<f64>, InputError> {
        Ok((0..steps).map(|_| 10.0 * rng.uniform()).collect())
    }
}

fn input<'a>(
    spec: &'a DecisionSpec,
    module: &'a mut dyn Module,
    entities: &[&str],
) -> RunInput<'a> {
    let mut state = Frame::new(entities.len());
    state.insert("level", vec![5.0; entities.len()]).unwrap();
    RunInput {
        rows: None,
        spec,
        entities: entities.iter().map(|e| e.to_string()).collect(),
        initial: InitialState {
            state,
            attributes: Frame::new(entities.len()),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("d".to_string(), Box::new(Noise) as Box<dyn InputSource>)]),
        module,
        hooks: Box::leak(Box::new(NoHooks)),
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        budgets: Budgets::default(),
    }
}

fn problems(err: DecisionError) -> Vec<String> {
    match err {
        DecisionError::Spec(e) => e.problems,
        other => panic!("expected a spec error, got {other:?}"),
    }
}

/// Whatever the batch size, the same answer: batches split by candidates, then scenarios.
#[test]
fn batch_size_never_changes_the_answer() -> Result<(), DecisionError> {
    let entities = ["a", "b", "c"];
    for (method, noisy) in [
        (SearchMethod::Auto, false),
        (SearchMethod::Halving, false),
        (SearchMethod::Auto, true),
    ] {
        let mut spec = unit();
        spec.search.method = method;
        spec.search.budget = 4;
        let mut results = vec![];
        for cap in [1, 7, 130, 1_000_000] {
            let mut m = Knob {
                noisy,
                ..Knob::default()
            };
            let mut run = input(&spec, &mut m, &entities);
            run.budgets.max_rows_per_batch = cap;
            results.push(optimize(run, false)?);
        }
        assert!(
            results.windows(2).all(|w| w[0] == w[1]),
            "{method:?}, noisy {noisy}"
        );
    }
    let spec = unit();
    let cands = [
        Candidate::from([("knob".to_string(), 1.0)]),
        Candidate::from([("knob".to_string(), 7.0)]),
    ];
    let mut details = vec![];
    for cap in [5, 130, 1_000_000] {
        let mut m = Knob::default();
        let mut run = input(&spec, &mut m, &entities);
        run.budgets.max_rows_per_batch = cap;
        details.push(evaluate(run, &cands, true)?);
    }
    assert!(details.windows(2).all(|w| w[0] == w[1]));
    let d = details[0].detail.as_ref().unwrap();
    assert_eq!(d.len(), 3);
    assert_eq!(d[0].steps.len(), 12);
    assert_eq!(d[0].steps[0].outputs.len(), 20 * 3, "one candidate's rows");
    Ok(())
}

/// Review Focus 5: nothing meets the constraint, so nothing is suggested, and every
/// candidate stays visible, the baseline included, with the violation and its margin.
#[test]
fn no_feasible_candidate_keeps_the_baseline_among_the_infeasible() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.constraints = vec!["p50(m) < -1".into()];
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a"]), false)?;
    assert!(out.top.is_empty());
    assert_eq!(out.infeasible.len(), 7, "every grid candidate");
    assert!(
        out.infeasible
            .iter()
            .any(|c| c.candidate == out.baseline.candidate)
    );
    assert!(!out.baseline.score.feasible);
    let v = &out.baseline.score.violations[0];
    assert_eq!(v.constraint, "p50(m) < -1");
    assert!(v.margin.unwrap() > 0.0);
    // Sensitivity still describes the best-ranked candidate's neighbourhood.
    assert_eq!(out.parameters.len(), 1);
    assert_eq!(out.parameters[0].points.len(), 7);
    Ok(())
}

/// Batches renumber candidates from 0; an error names the run's candidate, not the batch's.
#[test]
fn an_error_names_the_runs_candidate_not_the_batchs() {
    let spec = unit();
    let mut m = Knob {
        poison: Some(7.0),
        ..Knob::default()
    };
    let mut run = input(&spec, &mut m, &["a", "b", "c"]);
    // One candidate (20 scenarios × 3 entities) per batch.
    run.budgets.max_rows_per_batch = 60;
    let cands = [
        Candidate::from([("knob".to_string(), 1.0)]),
        Candidate::from([("knob".to_string(), 7.0)]),
    ];
    match evaluate(run, &cands, false).unwrap_err() {
        DecisionError::NonFinite {
            field, candidate, ..
        } => assert_eq!((field.as_str(), candidate), ("act", 2), "the baseline is 0"),
        other => panic!("expected NonFinite, got {other:?}"),
    }
}

/// Review Focus 5 under halving: candidates cut early stay in `infeasible`, summarized on
/// the scenarios they were scored on.
#[test]
fn under_halving_every_infeasible_candidate_is_kept_cut_ones_too() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.scenarios = 100;
    spec.constraints = vec!["p50(m) < -1".into()];
    spec.search.method = SearchMethod::Halving;
    spec.search.budget = 5;
    spec.search.top_k = 1;
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a"]), false)?;
    assert!(out.top.is_empty());
    let mut seen: Vec<f64> = out.infeasible.iter().map(|c| c.candidate["knob"]).collect();
    seen.sort_by(f64::total_cmp);
    seen.dedup();
    assert_eq!(
        seen.len(),
        5,
        "every evaluated candidate (n0 = 5): {seen:?}"
    );
    assert!(
        out.infeasible
            .iter()
            .any(|c| c.candidate == out.baseline.candidate)
    );
    assert!(
        out.infeasible
            .iter()
            .all(|c| !c.score.violations.is_empty())
    );
    let pairs: Vec<usize> = out
        .infeasible
        .iter()
        .map(|c| c.vs_baseline[0].n_pairs)
        .collect();
    assert!(
        pairs.contains(&100) && pairs.iter().any(|&n| n < 100),
        "{pairs:?}"
    );
    Ok(())
}

/// Detail split across scenario batches is joined per column; a column only some batches
/// have is refused, not dropped.
#[test]
fn a_column_only_some_batches_return_is_refused_in_detail() {
    let spec = unit();
    // The first batch's 12 steps set `extra`; later batches do not.
    let mut m = Knob {
        extra_for: 12,
        ..Knob::default()
    };
    let mut run = input(&spec, &mut m, &["a", "b", "c"]);
    run.budgets.max_rows_per_batch = 7;
    match evaluate(run, &[], true).unwrap_err() {
        DecisionError::Module(e) => assert!(e.why.contains("`extra`"), "{e}"),
        other => panic!("expected a Module error, got {other:?}"),
    }
}

/// Each row's value is finite, but the scenario total overflows: refused, never `inf`.
#[test]
fn a_metric_total_that_overflows_is_refused() {
    let mut spec = unit();
    let big = format!("{} * 100000000", vec!["1000000000000"; 25].join(" * "));
    let huge = spec::parse(&UNIT.replace(
        "metrics: { m: { sum: \"x\" } }",
        &format!("metrics: {{ m: {{ sum: \"x\" }}, huge: {{ sum: \"{big}\" }} }}"),
    ))
    .unwrap();
    spec.metrics = huge.metrics;
    let mut m = Knob::default();
    match evaluate(input(&spec, &mut m, &["a", "b"]), &[], false).unwrap_err() {
        DecisionError::NonFinite {
            field,
            entity,
            scenario,
            candidate,
            t,
        } => assert_eq!(
            (field.as_str(), entity.as_str(), scenario, candidate, t),
            ("huge", "b", 0, 0, 0),
            "the second entity's 1e308 overflows scenario 0's total at step 0"
        ),
        other => panic!("expected NonFinite, got {other:?}"),
    }
}

/// The best's and the baseline's goal with an assumed edge pinned at each end of its range
/// equal an `evaluate` of that candidate with the edge fixed there.
#[test]
fn edge_sensitivity_covers_baseline() -> Result<(), DecisionError> {
    let spec = refusals::with_ranged_edge();
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a"]), false)?;
    let best = out.top[0].candidate.clone();
    assert_ne!(
        best, out.baseline.candidate,
        "the test needs a best apart from the baseline"
    );
    assert_eq!(out.edges.len(), 1);
    let e = &out.edges[0];
    assert_eq!(e.edge, "lift");
    let at = |value: f64| -> Result<(Option<f64>, Option<f64>), DecisionError> {
        let mut fixed = spec.clone();
        fixed.causal[0].1.coefficient = Some(RangeSpec::Fixed(value));
        let mut m = Knob::default();
        let r = evaluate(
            input(&fixed, &mut m, &["a"]),
            std::slice::from_ref(&best),
            false,
        )?;
        Ok((r.candidates[0].score.value, r.candidates[1].score.value))
    };
    let (low, high) = (at(0.0)?, at(0.2)?);
    assert_eq!((e.baseline.at_low, e.best.at_low), low);
    assert_eq!((e.baseline.at_high, e.best.at_high), high);
    assert!(e.baseline.at_low.is_some() && e.best.at_high.is_some());
    Ok(())
}

/// A candidate halving cut early says how many scenarios scored it; one that ran them all
/// says so too.
#[test]
fn cut_candidates_report_scenarios_scored() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.scenarios = 100;
    spec.search.method = SearchMethod::Halving;
    spec.search.budget = 5;
    spec.search.top_k = 1;
    let mut feasible = spec.clone();
    spec.constraints = vec!["p50(m) < -1".into()];
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a"]), false)?;
    let scored: Vec<usize> = out.infeasible.iter().map(|c| c.scenarios_scored).collect();
    assert!(scored.iter().any(|&n| n < 100), "{scored:?}");
    assert!(scored.contains(&100), "{scored:?}");
    for c in &out.infeasible {
        assert_eq!(c.scenarios_scored, c.vs_baseline[0].n_pairs);
    }
    assert_eq!(out.baseline.scenarios_scored, 100);
    feasible.constraints = vec![];
    let out = optimize(input(&feasible, &mut m, &["a"]), false)?;
    assert_eq!(out.top[0].scenarios_scored, 100);
    let r = evaluate(input(&feasible, &mut m, &["a"]), &[], false)?;
    assert_eq!(r.candidates[0].scenarios_scored, 100);
    Ok(())
}

/// A held lever (`spec.held`, which a run's `hold:` extends) never moves: every candidate
/// the search scores carries its live value, so a comparison's "alone" side really is.
#[test]
fn a_held_lever_never_moves() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.held.insert("knob".into());
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.current = Some(Candidate::from([("knob".to_string(), 5.0)]));
    let out = optimize(run, false)?;
    let all = std::iter::once(&out.baseline)
        .chain(&out.top)
        .chain(&out.infeasible);
    for c in all {
        assert_eq!(c.candidate.get("knob"), Some(&5.0), "{:?}", c.candidate);
    }
    Ok(())
}
