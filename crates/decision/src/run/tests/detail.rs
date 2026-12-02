//! Detail summaries of the baseline and the top candidates.

use super::*;
use crate::detail::summarize_detail;

fn rows_of(rows: &[crate::DetailRow], candidate: usize, field: &str) -> Vec<f64> {
    (rows.iter())
        .filter(|r| r.candidate == candidate && r.field == field && r.entity == "a")
        .map(|r| r.quantiles["p50"].unwrap())
        .collect()
}

/// Two top candidates: baseline (0), then the top in order (1, 2), each entity × step ×
/// field once; the baseline is the live parameters, a top is what the search ranked.
#[test]
fn optimize_detail_covers_baseline_and_top() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.search.top_k = 2;
    let mut m = Knob::default();
    let out = optimize(input(&spec, &mut m, &["a", "b"]), true)?;
    assert_eq!(out.top.len(), 2);
    let rows = out.detail.expect("asked for");
    let fields = ["actions.act", "inputs.d", "outputs.x", "state.level"];
    let candidates: std::collections::BTreeSet<usize> = rows.iter().map(|r| r.candidate).collect();
    assert_eq!(candidates, [0, 1, 2].into());
    assert_eq!(rows.len(), 3 * 2 * 12 * fields.len());
    for f in fields {
        assert!(rows.iter().any(|r| r.field == f), "{f}");
    }
    // `act = knob` on every step: each candidate's action is its own parameter.
    let knob = |c: &Candidate| c["knob"];
    assert_eq!(
        rows_of(&rows, 0, "actions.act"),
        vec![knob(&out.baseline.candidate); 12]
    );
    assert_eq!(
        rows_of(&rows, 1, "actions.act"),
        vec![knob(&out.top[0].candidate); 12]
    );
    assert_eq!(
        rows_of(&rows, 2, "actions.act"),
        vec![knob(&out.top[1].candidate); 12]
    );
    // Not asked for: nothing, and the same result otherwise.
    let mut m = Knob::default();
    let plain = optimize(input(&spec, &mut m, &["a", "b"]), false)?;
    assert!(plain.detail.is_none());
    assert_eq!(plain.top, out.top);
    Ok(())
}

/// The re-run's scenarios and the walkthrough's quantile keys: keys follow the spec.
#[test]
fn detail_quantiles_are_type_7_with_spec_keys() {
    let spec = unit();
    let mut m = Knob::default();
    let out = evaluate(input(&spec, &mut m, &["a"]), &[], true).unwrap();
    let detail = out.detail.unwrap();
    let rows = summarize_detail(&spec, &["a".to_string()], &detail, &[0.0, 0.5, 1.0]);
    let r = rows
        .iter()
        .find(|r| r.field == "inputs.d" && r.t == 0)
        .unwrap();
    let mut col: Vec<f64> = detail[0].steps[0].inputs.get("d").unwrap().to_vec();
    col.sort_by(f64::total_cmp);
    assert_eq!(col.len(), 20);
    assert_eq!(
        r.quantiles.keys().cloned().collect::<Vec<_>>(),
        ["p0", "p100", "p50"]
    );
    assert_eq!(r.quantiles["p0"], Some(col[0]));
    assert_eq!(r.quantiles["p100"], Some(col[19]));
    assert_eq!(r.quantiles["p50"], Some((col[9] + col[10]) / 2.0));
}

/// The detail re-run of baseline + top is part of the budget: a cap that fits the search
/// (and its best-vs-baseline re-score) alone refuses once detail is asked for.
#[test]
fn detail_counts_in_budget() {
    let mut spec = unit();
    spec.search.top_k = 2;
    // 7 grid candidates, plus the baseline and top 2 re-scored on fresh scenarios, × 20
    // scenarios × 12 steps × 1 entity.
    let search_cells = (7 + 3) * 20 * 12;
    let run = |keep: bool, cap: u64| {
        let mut m = Knob::default();
        let mut r = input(&spec, &mut m, &["a"]);
        r.budgets.max_cells = cap;
        optimize(r, keep).map(|_| ())
    };
    assert!(run(false, search_cells).is_ok());
    match run(true, search_cells).unwrap_err() {
        DecisionError::OverBudget { candidates, .. } => assert_eq!(candidates, 7 + 3 + 3),
        other => panic!("expected OverBudget, got {other:?}"),
    }
    assert!(run(true, search_cells + 3 * 20 * 12).is_ok());
}

/// Out of wall time during the detail re-run: no detail for some candidates only.
#[test]
fn wall_time_in_the_detail_rerun_returns_no_detail() -> Result<(), DecisionError> {
    let mut spec = unit();
    spec.search.top_k = 2;
    let mut m = Knob::default();
    // The grid is one batch (12 steps); stop inside the re-run's first batch.
    let mut hooks = hooks::TestHooks {
        wall_on: Some(12 + 5),
        ..Default::default()
    };
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    let out = optimize(run, true)?;
    assert!(out.detail.is_none());
    assert_eq!(out.partial.map(|p| p.batches_done), Some(1));
    assert_eq!(out.baseline.scenarios_scored, 20, "the search stands");
    Ok(())
}

/// Detail is derived output: never saved, never loaded, so a resume recomputes it.
#[test]
fn detail_rerun_is_neither_saved_nor_loaded() -> Result<(), DecisionError> {
    let spec = unit();
    let mut m = Knob::default();
    let mut hooks = hooks::TestHooks::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    let first = optimize(run, true)?;
    assert_eq!(hooks.saves, 1, "the search's one batch only");
    let calls = m.calls;
    let mut m = Knob::default();
    let mut run = input(&spec, &mut m, &["a"]);
    run.hooks = &mut hooks;
    let second = optimize(run, true)?;
    assert_eq!(hooks.saves, 1);
    assert_eq!(
        m.calls,
        calls - 12,
        "the search is loaded, the detail recomputed"
    );
    assert_eq!(first.detail, second.detail);
    Ok(())
}
