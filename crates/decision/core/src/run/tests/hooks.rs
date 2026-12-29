//! Run hooks: a run stops between steps, resumes the batches that finished, and locates a
//! module error by the row the module named.

use std::cell::Cell;

use super::*;
use crate::hooks::{BatchKey, BatchTotals, RunHooks, Stop};

/// Stops as told and keeps what is saved, per (candidate, scenario) as the database does;
/// counts every call.
#[derive(Default)]
pub(super) struct TestHooks {
    pub(super) stops: Cell<usize>,
    /// The `n`th `stop()` call (1-based) and every later one returns `Cancelled`.
    pub(super) cancel_on: Option<usize>,
    /// The `n`th `stop()` call and every later one returns `WallTime`.
    pub(super) wall_on: Option<usize>,
    /// `WallTime` once this many batches are saved.
    pub(super) wall_after_saves: Option<usize>,
    pub(super) stored: BatchTotals,
    pub(super) saves: usize,
}

impl RunHooks for TestHooks {
    fn stop(&self) -> Option<Stop> {
        let n = self.stops.get() + 1;
        self.stops.set(n);
        let reached = |at: Option<usize>| at.is_some_and(|k| n >= k);
        if reached(self.cancel_on) {
            Some(Stop::Cancelled)
        } else if reached(self.wall_on) || self.wall_after_saves.is_some_and(|k| self.saves >= k) {
            Some(Stop::WallTime)
        } else {
            None
        }
    }

    fn load(&mut self, key: &BatchKey) -> Option<BatchTotals> {
        (key.candidates.iter())
            .map(|c| {
                let all = self.stored.get(c)?;
                let per = (key.scenarios.iter())
                    .map(|s| Some((*s, all.get(s)?.clone())))
                    .collect::<Option<_>>()?;
                Some((*c, per))
            })
            .collect()
    }

    fn save(&mut self, _: &BatchKey, totals: &BatchTotals) -> Result<(), String> {
        self.saves += 1;
        for (candidate, per) in totals {
            let all = self.stored.entry(*candidate).or_default();
            all.extend(per.clone());
        }
        Ok(())
    }
}

fn knob(v: f64) -> Candidate {
    Candidate::from([("knob".to_string(), v)])
}

/// `stop()` is asked before each step; the third ask (before step 2) cancels the run.
#[test]
fn cancel_stops_at_next_step() {
    let spec = unit();
    let mut m = Knob::default();
    let mut hooks = TestHooks {
        cancel_on: Some(3),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    match optimize(run, false).unwrap_err() {
        DecisionError::Cancelled { t } => assert_eq!(t, 2),
        other => panic!("expected Cancelled, got {other:?}"),
    }
    assert_eq!(m.calls, 2, "steps 0 and 1 ran, step 2 never started");
    assert_eq!(hooks.saves, 0, "no batch finished");
}

/// One candidate per batch (20 scenarios × 1 entity); out of time once two batches finished:
/// the third is abandoned before its first step and the result holds the first two.
#[test]
fn wall_time_returns_partial_from_finished_batches() -> Result<(), DecisionError> {
    let spec = unit();
    let mut m = Knob::default();
    let mut hooks = TestHooks {
        wall_after_saves: Some(2),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.budgets.max_rows_per_batch = 20;
    run.hooks = &mut hooks;
    let out = optimize(run, false)?;
    assert_eq!(
        out.partial,
        Some(Partial {
            reason: Stop::WallTime,
            batches_done: 2
        })
    );
    assert_eq!(out.baseline.scenarios_scored, 20);
    let scored: Vec<&CandidateResult> = out.top.iter().chain(&out.infeasible).collect();
    assert_eq!(scored.len(), 2, "the baseline and one other: {scored:?}");
    assert!(scored.iter().all(|c| c.scenarios_scored == 20));
    assert_eq!(
        m.calls,
        2 * 12,
        "two batches of 12 steps, the third never stepped"
    );

    // `evaluate` keeping detail (which saves nothing): out of time before the second
    // batch's first step (stop check 13), so the baseline finished and the two after it did not.
    let mut m = Knob::default();
    let mut hooks = TestHooks {
        wall_on: Some(12 + 1),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.budgets.max_rows_per_batch = 20;
    run.hooks = &mut hooks;
    let out = evaluate(run, &[knob(1.0), knob(7.0)], true)?;
    assert_eq!(out.partial.map(|p| p.batches_done), Some(1));
    let scored: Vec<usize> = out.candidates.iter().map(|c| c.scenarios_scored).collect();
    assert_eq!(scored, [20, 0, 0]);
    let detail = out.detail.expect("asked for");
    assert_eq!(detail.len(), 3, "one per candidate, in order");
    assert_eq!(detail[0].steps.len(), 12);
    assert!(detail[1].steps.is_empty() && detail[2].steps.is_empty());
    Ok(())
}

/// Out of time during the edge re-runs: the search's result stands, and an edge whose
/// re-runs did not all finish is left out rather than reported from part of them.
#[test]
fn wall_time_during_sensitivity_keeps_the_search() -> Result<(), DecisionError> {
    let spec = refusals::with_ranged_edge();
    let mut m = Knob::default();
    let full = optimize(input(&spec, &mut m, &["a"]), false)?;
    assert_eq!(full.edges.len(), 1);
    let mut m = Knob::default();
    // The grid is one batch (12 steps); the best's low end is 12 more; stop in its high end.
    let mut hooks = TestHooks {
        wall_on: Some(12 + 12 + 5),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    let out = optimize(run, false)?;
    assert_eq!(out.partial.map(|p| p.batches_done), Some(1));
    assert!(out.edges.is_empty(), "{:?}", out.edges);
    assert_eq!((&out.baseline, &out.top), (&full.baseline, &full.top));
    Ok(())
}

/// A batch whose totals load is not run again: a run over a complete store calls the module
/// never, and one over the store an interrupted run left calls it only for the rest. Both
/// return what an uninterrupted run returns.
#[test]
fn loaded_batches_are_not_rerun() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.scenarios = 40;
    spec.search.method = SearchMethod::Halving;
    spec.search.budget = 5;
    spec.search.top_k = 1;
    let entities = ["a", "b"];
    // 30 rows a batch: the first round's 20 scenarios × 2 entities of a candidate split
    // into 15 + 5 scenarios, so the keys cover scenario splits too.
    let cap = 30;
    let mut m = Knob::default();
    let mut hooks = TestHooks::default();
    let mut run = input(&spec, &mut m, &entities);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = &mut hooks;
    let first = optimize(run, false)?;
    assert!(first.partial.is_none());
    let (all_calls, all_saves) = (m.calls, hooks.saves);
    assert!(all_saves > 2, "several batches: {all_saves}");

    let mut m = Knob::default();
    let mut again = TestHooks {
        stored: hooks.stored.clone(),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &entities);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = &mut again;
    let second = optimize(run, false)?;
    // Only the best-vs-baseline re-score runs again: it is not saved, and its scenarios
    // are the fresh ones past the search's.
    assert!(
        m.scenarios_seen.iter().all(|&s| s >= spec.scenarios),
        "every search batch loaded: {:?}",
        m.scenarios_seen
    );
    assert_eq!(again.saves, 0);
    assert_eq!(second, first);

    // Interrupted after two batches, then resumed over what it saved.
    let mut m = Knob::default();
    let mut cut = TestHooks {
        wall_after_saves: Some(2),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &entities);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = &mut cut;
    assert!(optimize(run, false)?.partial.is_some());
    let done_calls = m.calls;
    let mut m = Knob::default();
    let mut resumed = TestHooks {
        stored: cut.stored,
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &entities);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = &mut resumed;
    let third = optimize(run, false)?;
    assert_eq!(
        m.calls,
        all_calls - done_calls,
        "only the unfinished batches ran"
    );
    assert_eq!(resumed.saves, all_saves - 2);
    assert_eq!(third, first);
    Ok(())
}

/// Batches are looked up per (candidate, scenario), so a resume may cut them differently
/// (another `max_rows_per_batch`): a new batch whose pairs are all stored loads, one only
/// partly stored runs again whole, and the result is the uninterrupted run's.
#[test]
fn a_resume_at_another_batch_size_loads_what_is_stored() -> Result<(), DecisionError> {
    let spec = unit();
    // 20 rows a candidate, two candidates a batch: candidates 0 to 3 of 7 are stored.
    let mut cut = TestHooks {
        wall_after_saves: Some(2),
        ..TestHooks::default()
    };
    let (partial, _) = optimize_at(&spec, 40, &mut cut)?;
    assert!(partial.partial.is_some());
    for (cap, loaded, why) in [
        (80, 1, "0-3 in one batch"),
        (20, 4, "one candidate a batch"),
        (10, 8, "half of a candidate's scenarios a batch"),
        (60, 1, "0-2 load, 3-5 straddles what is stored"),
    ] {
        let mut fresh = TestHooks::default();
        let (whole, whole_calls) = optimize_at(&spec, cap, &mut fresh)?;
        let mut resumed = TestHooks {
            stored: cut.stored.clone(),
            ..TestHooks::default()
        };
        let (out, calls) = optimize_at(&spec, cap, &mut resumed)?;
        assert_eq!(fresh.saves - resumed.saves, loaded, "cap {cap}: {why}");
        assert_eq!(
            whole_calls - calls,
            loaded * 12,
            "cap {cap}: the module is not called for a loaded batch"
        );
        assert_eq!(out, whole, "cap {cap}");
    }
    Ok(())
}

/// One entity's `optimize` at `cap` rows a batch: its result and its module calls.
fn optimize_at(
    spec: &DecisionSpec,
    cap: usize,
    hooks: &mut TestHooks,
) -> Result<(OptimizeResult, usize), DecisionError> {
    let mut m = Knob::default();
    let mut run = input(spec, &mut m, &["a"]);
    run.budgets.max_rows_per_batch = cap;
    run.hooks = hooks;
    let out = optimize(run, false)?;
    Ok((out, m.calls))
}

/// Fails its policy on in-batch `row` for the candidate whose `knob` is `on`.
struct FailsOnRow {
    row: usize,
    on: f64,
}

impl Module for FailsOnRow {
    fn policy(&mut self, export: &str, b: &PolicyBatch<'_>) -> Result<Frame, ModuleError> {
        let knob = b.parameters.get("knob").unwrap();
        if knob[0] == self.on {
            return Err(ModuleError {
                export: export.into(),
                t: b.t,
                why: "boom".into(),
                row: Some(self.row),
            });
        }
        let mut f = Frame::new(knob.len());
        f.insert("act", knob.to_vec()).unwrap();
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

fn throwing_input<'a>(spec: &'a DecisionSpec, module: &'a mut FailsOnRow) -> RunInput<'a> {
    let mut state = Frame::new(2);
    state.insert("level", vec![5.0; 2]).unwrap();
    RunInput {
        rows: None,
        spec,
        entities: vec!["B".into(), "A".into()],
        initial: InitialState {
            state,
            attributes: Frame::new(2),
            history: BTreeMap::new(),
            forecast: None,
        },
        inputs: BTreeMap::from([("d".to_string(), Box::new(Noise) as Box<dyn InputSource>)]),
        module,
        external_coefficients: BTreeMap::new(),
        current: None,
        overrides: vec![],
        entity_live: vec![],
        // One candidate (20 scenarios × 2 entities) per batch.
        budgets: Budgets {
            max_rows_per_batch: 40,
            ..Budgets::default()
        },
        hooks: Box::leak(Box::new(NoHooks)),
    }
}

/// Row 4 of a 2-entity batch is scenario 2's first entity; the candidate is the run's id.
#[test]
fn module_error_with_row_names_entity() {
    let spec = unit();
    let mut m = FailsOnRow { row: 4, on: 7.0 };
    let err = evaluate(
        throwing_input(&spec, &mut m),
        &[knob(1.0), knob(7.0)],
        false,
    );
    match err.unwrap_err() {
        DecisionError::ModuleAt {
            export,
            entity,
            scenario,
            candidate,
            t,
            why,
        } => assert_eq!(
            (
                export.as_str(),
                entity.as_str(),
                scenario,
                candidate,
                t,
                why.as_str()
            ),
            ("p", "B", 2, 2, 0, "boom")
        ),
        other => panic!("expected ModuleAt, got {other:?}"),
    }
    // A row outside the batch cannot be located: reported as the module's error, saying so.
    let mut m = FailsOnRow { row: 40, on: 3.0 };
    match evaluate(throwing_input(&spec, &mut m), &[], false).unwrap_err() {
        DecisionError::Module(e) => {
            assert!(e.why.contains("boom") && e.why.contains("row 40"), "{e}");
        }
        other => panic!("expected Module, got {other:?}"),
    }
}

/// Detail is derived output, not a checkpoint: a run that keeps it saves nothing, and on a
/// resume recomputes those batches.
#[test]
fn keep_detail_batches_are_not_saved() -> Result<(), DecisionError> {
    let spec = unit();
    let mut m = Knob::default();
    let mut hooks = TestHooks::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.budgets.max_rows_per_batch = 20;
    run.hooks = &mut hooks;
    let out = evaluate(run, &[knob(1.0), knob(7.0)], true)?;
    assert_eq!(out.detail.map(|d| d.len()), Some(3));
    assert_eq!(hooks.saves, 0);
    assert!(hooks.stored.is_empty());
    Ok(())
}

/// Out of time before the baseline's first batch finished: a partial result with nothing
/// scored, not a panic.
#[test]
fn wall_time_before_the_first_batch_scores_nothing() -> Result<(), DecisionError> {
    let spec = unit();
    let mut m = Knob::default();
    let mut hooks = TestHooks {
        wall_on: Some(1),
        ..TestHooks::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    let out = optimize(run, false)?;
    assert_eq!(out.partial.map(|p| p.batches_done), Some(0));
    assert_eq!(out.baseline.scenarios_scored, 0);
    assert_eq!(out.baseline.score.value, None);
    assert_eq!(m.calls, 0);
    Ok(())
}
