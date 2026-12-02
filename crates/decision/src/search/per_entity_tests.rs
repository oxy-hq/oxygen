use super::*;
use crate::spec::GoalSpec;

fn goal(maximize: &str, constraints: &[&str]) -> Goal {
    let spec = GoalSpec {
        maximize: Some(maximize.into()),
        minimize: None,
    };
    let c: Vec<String> = constraints.iter().map(|s| s.to_string()).collect();
    Goal::compile(&spec, &c, &["profit".into(), "spend".into()]).unwrap()
}

/// A deterministic table: entity `e` at level `k` earns a concave profit peaking at a
/// level of its own, plus scenario noise, and spends `k`.
fn table(entities: usize, levels: usize, scenarios: u32) -> Contributions {
    let per_entity = (0..entities)
        .map(|e| {
            let peak = (e * 7 + 3) % levels;
            (0..levels)
                .map(|k| {
                    (0..scenarios)
                        .map(|s| {
                            let wiggle = (((e * 31 + k * 17 + s as usize * 13) % 11) as f64) / 10.0;
                            let d = k as f64 - peak as f64;
                            let profit = 10.0 - d * d + wiggle * (1.0 + e as f64);
                            let m = BTreeMap::from([
                                ("profit".to_string(), profit),
                                ("spend".to_string(), k as f64),
                            ]);
                            (s, m)
                        })
                        .collect()
                })
                .collect()
        })
        .collect();
    Contributions {
        per_entity,
        live: vec![0; entities],
    }
}

/// Every combination, scored: the brute force the ascent is checked against.
fn brute(c: &Contributions, g: &Goal) -> (Vec<usize>, Score) {
    let sizes: Vec<usize> = c.per_entity.iter().map(Vec::len).collect();
    let mut choice = vec![0; sizes.len()];
    let mut best: Option<(Vec<usize>, Score)> = None;
    loop {
        let s = g.score(&joint(c, &choice));
        if best.as_ref().is_none_or(|(_, b)| better(&s, b)) {
            best = Some((choice.clone(), s));
        }
        let mut i = 0;
        loop {
            if i == sizes.len() {
                return best.unwrap();
            }
            choice[i] += 1;
            if choice[i] < sizes[i] {
                break;
            }
            choice[i] = 0;
            i += 1;
        }
    }
}

/// A mean goal with no constraint is separable: the ascent is the brute-force optimum,
/// in one changing pass and one confirming pass.
#[test]
fn a_separable_goal_reaches_the_brute_force_optimum() {
    let c = table(4, 5, 12);
    let g = goal("mean(profit)", &[]);
    let a = ascend(&c, &g);
    let (best, score) = brute(&c, &g);
    assert_eq!(a.choice, best);
    assert!((a.score.value.unwrap() - score.value.unwrap()).abs() < 1e-9);
    assert!(a.converged && a.passes <= 2, "{a:?}");
}

/// Under a quantile goal and a constraint over the totals, never worse than live, and
/// feasible when live was.
#[test]
fn under_a_constraint_it_is_never_worse_than_live() {
    let c = table(5, 4, 15);
    let g = goal("p50(profit)", &["p95(spend) <= 6"]);
    let live = g.score(&joint(&c, &c.live));
    assert!(live.feasible);
    let a = ascend(&c, &g);
    assert!(a.score.feasible, "{a:?}");
    assert!(a.score.value.unwrap() >= live.value.unwrap());
    let spend: f64 = a.choice.iter().map(|&k| k as f64).sum();
    assert!(spend <= 6.0, "{a:?}");
    // Brute force can only do as well or better.
    let (_, best) = brute(&c, &g);
    assert!(best.value.unwrap() >= a.score.value.unwrap() - 1e-9);
}

/// Entities with different numbers of levels, and one with a single level (a hand
/// override), which never moves.
#[test]
fn ragged_levels_and_a_fixed_entity() {
    let mut c = table(3, 5, 8);
    c.per_entity[1].truncate(1);
    c.per_entity[2].truncate(3);
    let a = ascend(&c, &goal("mean(profit)", &[]));
    assert_eq!(a.choice[1], 0);
    assert!(a.choice[2] < 3);
    let (best, _) = brute(&c, &goal("mean(profit)", &[]));
    assert_eq!(a.choice, best);
}

/// Nothing better than live: live is kept, in one pass.
#[test]
fn live_already_best_is_kept() {
    let mut c = table(2, 3, 5);
    c.live = brute(&c, &goal("mean(profit)", &[])).0;
    let a = ascend(&c, &goal("mean(profit)", &[]));
    assert_eq!(a.choice, c.live);
    assert_eq!(a.passes, 1);
}
