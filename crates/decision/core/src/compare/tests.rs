use super::*;
use crate::DecisionError;
use crate::goal::Score;
use oxy_simulation::race::NoInference;
use std::collections::BTreeMap;

fn ev(
    id: usize,
    cand: &[(&str, f64)],
    scenarios: u32,
    f: impl Fn(u32) -> f64,
    goal: f64,
) -> Evaluated {
    let per_scenario: BTreeMap<u32, BTreeMap<String, f64>> = (0..scenarios)
        .map(|s| (s, BTreeMap::from([("profit".to_string(), f(s))])))
        .collect();
    Evaluated {
        id,
        candidate: cand.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        scenarios_scored: scenarios as usize,
        score: Score {
            value: Some(goal),
            feasible: true,
            violations: vec![],
        },
        per_scenario,
    }
}

#[test]
fn paired_diff_over_shared_scenarios() {
    let c = ev(1, &[], 4, |s| 10.0 + s as f64 * 2.0, 0.0);
    let b = ev(0, &[], 6, |s| s as f64, 0.0);
    let d = compare(&c, &b).unwrap();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].metric, "profit");
    assert_eq!(d[0].n_pairs, 4);
    // diffs: 10, 11, 12, 13
    assert_eq!(d[0].mean_diff, Some(11.5));
    assert!(matches!(d[0].inference, Inference::Tested(_)));
}

#[test]
fn one_scenario_is_withheld_not_nan() {
    let c = ev(1, &[], 1, |_| 5.0, 0.0);
    let b = ev(0, &[], 1, |_| 3.0, 0.0);
    let d = compare(&c, &b).unwrap();
    assert_eq!(d[0].n_pairs, 1);
    assert_eq!(d[0].mean_diff, Some(2.0));
    assert_eq!(d[0].inference, Inference::Withheld(NoInference::SinglePair));
}

#[test]
fn identical_candidates_are_a_dead_heat() {
    let b = ev(0, &[], 5, |s| s as f64 * 1.5, 0.0);
    let d = compare(&b, &b).unwrap();
    assert_eq!(d[0].mean_diff, Some(0.0));
    assert_eq!(
        d[0].inference,
        Inference::Withheld(NoInference::IdenticalArms)
    );
}

#[test]
fn no_shared_scenarios_has_no_mean() {
    let c = ev(1, &[], 0, |_| 0.0, 0.0);
    let mut c = c;
    c.per_scenario
        .insert(9, BTreeMap::from([("profit".to_string(), 1.0)]));
    let b = ev(0, &[], 3, |_| 0.0, 0.0);
    let d = compare(&c, &b).unwrap();
    assert_eq!(d[0].n_pairs, 0);
    assert_eq!(d[0].mean_diff, None);
    assert_eq!(d[0].inference, Inference::Withheld(NoInference::NoPairs));
}

#[test]
fn infinite_paired_difference_is_refused_not_panicked() {
    // 1.7e308 - (-1.7e308) overflows; statrs would panic on the infinite difference.
    let c = ev(3, &[], 3, |_| 1.7e308, 0.0);
    let b = ev(0, &[], 3, |_| -1.7e308, 0.0);
    match compare(&c, &b) {
        Err(DecisionError::NonFiniteSummary {
            metric,
            candidate,
            what,
        }) => assert_eq!(
            (metric.as_str(), candidate, what),
            ("profit", 3, "paired difference")
        ),
        other => panic!("expected NonFiniteSummary, got {other:?}"),
    }
}

#[test]
fn parameter_sensitivity_holds_others_fixed() {
    let mut all = Vec::new();
    let mut id = 0;
    for a in [1.0, 2.0, 3.0] {
        for b in [10.0, 20.0] {
            all.push(ev(id, &[("a", a), ("b", b)], 3, |_| 0.0, a * 100.0 + b));
            id += 1;
        }
    }
    // a partially scored candidate is ignored
    all.push(ev(id, &[("a", 4.0), ("b", 20.0)], 1, |_| 0.0, 999.0));
    let best = all[3].clone(); // a=2, b=20
    let s = parameter_sensitivity(&best, &all, 3);
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].parameter, "a");
    assert_eq!(s[0].points, vec![(1.0, 120.0), (2.0, 220.0), (3.0, 320.0)]);
    assert_eq!(s[0].spread, Some(200.0));
    assert_eq!(s[1].parameter, "b");
    assert_eq!(s[1].points, vec![(10.0, 210.0), (20.0, 220.0)]);
    assert_eq!(s[1].spread, Some(10.0));
}

#[test]
fn a_single_point_has_no_spread() {
    // Only the best itself scored every scenario: one point is no sensitivity reading.
    let best = ev(0, &[("a", 2.0)], 3, |_| 0.0, 50.0);
    let partial = ev(1, &[("a", 3.0)], 1, |_| 0.0, 80.0);
    let s = parameter_sensitivity(&best, &[best.clone(), partial], 3);
    assert_eq!(s[0].points, vec![(2.0, 50.0)]);
    assert_eq!(s[0].spread, None);
}

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
}

/// Sorted 0.005, 0.01, 0.03, 0.04 times 4, 3, 2, 1 is 0.02, 0.03, 0.06, 0.04; the last
/// is raised to 0.06 so the adjusted values keep the raw ones' order.
#[test]
fn holm_steps_down_and_keeps_the_raw_order() {
    let got = holm(&[0.01, 0.04, 0.03, 0.005]);
    assert!(close(&got, &[0.03, 0.06, 0.06, 0.02]), "{got:?}");
}

#[test]
fn holm_caps_at_one() {
    assert!(close(&holm(&[0.6, 0.7]), &[1.0, 1.0]));
}

#[test]
fn holm_of_one_test_is_its_p_value() {
    assert!(close(&holm(&[0.2]), &[0.2]));
    assert!(holm(&[]).is_empty());
}

#[test]
fn holm_never_lowers_a_p_value_and_ties_stay_tied() {
    let p = [0.2, 0.01, 0.2, 0.5, 0.049];
    let adj = holm(&p);
    assert!(p.iter().zip(&adj).all(|(raw, a)| a >= raw && *a <= 1.0));
    assert_eq!(adj[0], adj[2]);
}

/// Only tested diffs count, and a withheld one keeps no adjusted p-value.
#[test]
fn adjust_holm_skips_withheld_tests() {
    let base = ev(0, &[("k", 1.0)], 4, |_| 1.0, 1.0);
    let same = ev(1, &[("k", 1.0)], 4, |_| 1.0, 1.0);
    let noisy = ev(
        2,
        &[("k", 2.0)],
        4,
        |s| 1.0 + s as f64 * 0.5 + (s % 2) as f64,
        1.0,
    );
    let mut diffs = compare(&same, &base).unwrap();
    diffs.extend(compare(&noisy, &base).unwrap());
    adjust_holm(diffs.iter_mut());
    assert!(matches!(
        diffs[0].inference,
        Inference::Withheld(NoInference::IdenticalArms)
    ));
    assert_eq!(diffs[0].p_adjusted, None);
    let Inference::Tested(t) = &diffs[1].inference else {
        panic!("{:?}", diffs[1].inference)
    };
    assert_eq!(diffs[1].p_adjusted, Some(t.p_value), "a family of one");
}
