use std::collections::BTreeMap;

use super::*;

fn totals(cols: &[(&str, &[f64])]) -> Totals {
    let n = cols[0].1.len();
    (0..n)
        .map(|k| {
            let m = cols
                .iter()
                .map(|(name, v)| (name.to_string(), v[k]))
                .collect();
            (k as u32, m)
        })
        .collect()
}

fn names(n: &[&str]) -> Vec<String> {
    n.iter().map(|s| s.to_string()).collect()
}

fn max(e: &str) -> GoalSpec {
    GoalSpec {
        maximize: Some(e.into()),
        minimize: None,
    }
}

fn score(c: &[&str]) -> Score {
    let m = totals(&[
        ("revenue", &[10.0, 20.0, 30.0]),
        ("stockout_days", &[0.0, 1.0, 5.0]),
    ]);
    let cs: Vec<String> = c.iter().map(|s| s.to_string()).collect();
    Goal::compile(
        &max("p50(revenue)"),
        &cs,
        &names(&["revenue", "stockout_days"]),
    )
    .unwrap()
    .score(&m)
}

fn s(value: f64, feasible: bool, margin: f64) -> Score {
    let violations = if feasible {
        vec![]
    } else {
        vec![Violation {
            constraint: "c".into(),
            lhs: None,
            rhs: None,
            margin: Some(margin),
        }]
    };
    Score {
        value: Some(value),
        feasible,
        violations,
    }
}

#[test]
fn the_design_goal_scores() {
    let m = totals(&[
        ("revenue", &[10.0, 20.0, 30.0]),
        ("storage_cost", &[1.0, 2.0, 3.0]),
    ]);
    let g = Goal::compile(
        &max("p50(revenue) - p50(storage_cost)"),
        &[],
        &names(&["revenue", "storage_cost"]),
    )
    .unwrap();
    let sc = g.score(&m);
    assert_eq!(sc.value, Some(18.0));
    assert!(sc.feasible && sc.violations.is_empty());
}

#[test]
fn a_violated_constraint_reports_its_margin() {
    let sc = score(&["p95(stockout_days) <= 2"]);
    assert!(!sc.feasible);
    let v = &sc.violations[0];
    assert_eq!(v.constraint, "p95(stockout_days) <= 2");
    assert!((v.lhs.unwrap() - 4.6).abs() < 1e-9 && v.rhs == Some(2.0));
    assert!((v.margin.unwrap() - 2.6).abs() < 1e-9);
}

#[test]
fn satisfied_and_strict_tie_constraints() {
    assert!(score(&["p95(stockout_days) <= 5", "mean(revenue) >= 20"]).feasible);
    let tie = score(&["p50(revenue) < 20"]);
    assert!(!tie.feasible);
    assert_eq!(tie.violations[0].margin, Some(0.0));
    assert!(score(&["p50(revenue) <= 20"]).feasible);
}

#[test]
fn minimize_ranks_lower_first() {
    let m = |v: f64| totals(&[("cost", &[v])]);
    let g = Goal::compile(
        &GoalSpec {
            maximize: None,
            minimize: Some("mean(cost)".into()),
        },
        &[],
        &names(&["cost"]),
    )
    .unwrap();
    let scores = [g.score(&m(5.0)), g.score(&m(2.0)), g.score(&m(9.0))];
    assert_eq!(scores[1].value, Some(-2.0));
    assert_eq!(rank(&scores), vec![1, 0, 2]);
}

#[test]
fn feasible_beats_infeasible_then_margin() {
    let scores = [
        s(0.0, false, 1.0),
        s(5.0, true, 0.0),
        s(0.0, false, 0.5),
        s(9.0, true, 0.0),
    ];
    assert_eq!(rank(&scores), vec![3, 1, 2, 0]);
    let none = Score {
        value: None,
        feasible: true,
        violations: vec![],
    };
    assert_eq!(
        rank(&[none.clone(), s(1.0, true, 0.0), none]),
        vec![1, 0, 2]
    );
}

#[test]
fn equality_and_non_comparisons_are_refused() {
    let m = names(&["x"]);
    let g = max("p50(x)");
    let eq = Goal::compile(&g, &["p50(x) == 2".into()], &m).unwrap_err();
    assert!(eq.problems[0].contains("p50(x) == 2") && eq.problems[0].contains("equality"));
    assert!(Goal::compile(&g, &["p50(x) != 2".into()], &m).is_err());
    assert!(Goal::compile(&g, &["p50(x) + 1".into()], &m).is_err());
}

#[test]
fn unknown_metrics_and_bad_goals_are_refused() {
    let m = names(&["x"]);
    let e = Goal::compile(&max("p50(y)"), &["mean(z) <= 1".into()], &m).unwrap_err();
    assert_eq!(e.problems.len(), 2);
    assert!(e.problems[0].contains('y') && e.problems[1].contains('z'));
    assert!(Goal::compile(&max("x"), &[], &m).is_err());
    let both = GoalSpec {
        maximize: Some("p50(x)".into()),
        minimize: Some("p50(x)".into()),
    };
    assert!(Goal::compile(&both, &[], &m).is_err());
}

#[test]
fn no_scenarios_and_non_finite_values_never_leave_as_numbers() {
    let m = names(&["x"]);
    let g = Goal::compile(&max("p50(x)"), &["p50(x) <= 1".into()], &m).unwrap();
    let empty = g.score(&Totals::new());
    assert_eq!(
        empty,
        Score {
            value: None,
            feasible: true,
            violations: vec![]
        }
    );

    let t = totals(&[("x", &[0.0, 0.0])]);
    let div = Goal::compile(&max("1 / p50(x)"), &["1 / p50(x) <= 1".into()], &m).unwrap();
    let sc = div.score(&t);
    assert_eq!(sc.value, None);
    assert!(!sc.feasible);
    let v = &sc.violations[0];
    assert_eq!((v.lhs, v.rhs, v.margin), (None, Some(1.0), None));
}

#[test]
fn a_scenario_missing_a_metric_is_skipped() {
    let mut t = totals(&[("x", &[1.0, 3.0])]);
    t.insert(9, BTreeMap::new());
    let g = Goal::compile(&max("mean(x)"), &[], &names(&["x"])).unwrap();
    assert_eq!(g.score(&t).value, Some(2.0));
}

#[test]
fn unevaluable_constraint_has_no_sentinels() {
    // Scenarios exist but none carries `stockout_days`: the left side has no values.
    let mut t = Totals::new();
    t.insert(0, BTreeMap::from([("revenue".to_string(), 1.0)]));
    let m = names(&["revenue", "stockout_days"]);
    let g = Goal::compile(
        &max("p50(revenue)"),
        &["p95(stockout_days) <= 2".into()],
        &m,
    )
    .unwrap();
    let sc = g.score(&t);
    assert!(!sc.feasible);
    let v = &sc.violations[0];
    assert_eq!((v.lhs, v.rhs, v.margin), (None, Some(2.0), None));
}

#[test]
fn reads_names_every_metric_of_the_goal_and_its_constraints_once() {
    let m = names(&["cost", "revenue", "stockout_days", "units"]);
    let g = Goal::compile(
        &max("mean(revenue) - p90(cost)"),
        &["p95(stockout_days) <= mean(revenue)".into()],
        &m,
    )
    .unwrap();
    assert_eq!(
        g.reads().into_iter().collect::<Vec<_>>(),
        ["cost", "revenue", "stockout_days"]
    );
}
