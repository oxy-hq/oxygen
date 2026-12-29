use std::collections::BTreeMap;

use super::*;
use crate::Rng;
use crate::alloc_count::counted;
use crate::spec::GoalSpec;

/// Each entity's totals under each of its levels, as the step loop returns them, and each
/// entity's live level.
#[derive(Clone)]
struct Table {
    per_entity: Vec<Vec<Totals>>,
    live: Vec<usize>,
}

impl Table {
    fn pack(&self, goal: &Goal) -> Contributions {
        let scenarios: Vec<u32> = self.per_entity[0][0].keys().copied().collect();
        let mut c = Contributions::new(goal, &scenarios, self.live.clone());
        for (e, levels) in self.per_entity.iter().enumerate() {
            levels.iter().for_each(|totals| c.push(e, totals));
        }
        c
    }

    fn ascend(&self, goal: &Goal) -> Ascent {
        super::ascend(&self.pack(goal), goal)
    }

    /// The joint totals of one level per entity.
    fn joint(&self, choice: &[usize]) -> Totals {
        let mut t = Totals::new();
        for (e, &k) in choice.iter().enumerate() {
            add(&mut t, &self.per_entity[e][k], 1.0);
        }
        t
    }
}

fn add(into: &mut Totals, from: &Totals, sign: f64) {
    for (s, metrics) in from {
        let cell = into.entry(*s).or_default();
        for (m, v) in metrics {
            *cell.entry(m.clone()).or_insert(0.0) += sign * v;
        }
    }
}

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
fn table(entities: usize, levels: usize, scenarios: u32) -> Table {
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
    Table {
        per_entity,
        live: vec![0; entities],
    }
}

/// Every combination, scored: the brute force the ascent is checked against.
fn brute(c: &Table, g: &Goal) -> (Vec<usize>, Score) {
    let sizes: Vec<usize> = c.per_entity.iter().map(Vec::len).collect();
    let mut choice = vec![0; sizes.len()];
    let mut best: Option<(Vec<usize>, Score)> = None;
    loop {
        let s = g.score(&c.joint(&choice));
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
    let a = c.ascend(&g);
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
    let live = g.score(&c.joint(&c.live));
    assert!(live.feasible);
    let a = c.ascend(&g);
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
    let a = c.ascend(&goal("mean(profit)", &[]));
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
    let a = c.ascend(&goal("mean(profit)", &[]));
    assert_eq!(a.choice, c.live);
    assert_eq!(a.passes, 1);
}

/// The heap allocations of an ascent that keeps live: one pass, every other level scored.
fn allocations(levels: usize, scenarios: u32) -> u64 {
    let g = goal("mean(profit)", &[]);
    let mut c = table(3, levels, scenarios);
    c.live = brute(&c, &g).0;
    let packed = c.pack(&g);
    let (a, seen) = counted(usize::MAX, || ascend(&packed, &g));
    assert_eq!((a.passes, &a.choice), (1, &c.live));
    seen.all
}

/// DE-22: scoring one more level costs the same number of allocations whatever the
/// scenarios. The ascent used to clone every scenario's map, and a metric name per cell,
/// for each level it tried.
#[test]
fn scoring_a_level_allocates_nothing_per_scenario() {
    // The same six levels more per entity at both sizes; what an ascent allocates once
    // (its scratch) cancels.
    let six_more = |scenarios| allocations(9, scenarios) - allocations(3, scenarios);
    assert_eq!(six_more(20), six_more(200));
}

/// DE-22: a level is held as numbers, so keeping one costs the same allocations whatever
/// the scenarios.
#[test]
fn packing_a_level_allocates_nothing_per_scenario() {
    let g = goal("mean(profit)", &["p95(spend) <= 6"]);
    let pack = |scenarios| {
        let t = table(1, 1, scenarios);
        let mut c = Contributions::new(&g, &(0..scenarios).collect::<Vec<_>>(), t.live);
        counted(usize::MAX, || c.push(0, &t.per_entity[0][0])).1.all
    };
    assert_eq!(pack(20), pack(200));
}

/// The ascent before DE-22, on the maps themselves: what the packed one must match bit for
/// bit.
fn ascend_on_maps(t: &Table, goal: &Goal, max_passes: usize) -> Ascent {
    let mut choice = t.live.clone();
    let (mut passes, mut converged) = (0, false);
    while passes < max_passes && !converged {
        passes += 1;
        let mut totals = t.joint(&choice);
        let mut score = goal.score(&totals);
        converged = true;
        for (e, levels) in t.per_entity.iter().enumerate() {
            let current = choice[e];
            let mut best: Option<(usize, Score, Totals)> = None;
            for (k, contribution) in levels.iter().enumerate().filter(|(k, _)| *k != current) {
                let mut moved = totals.clone();
                add(&mut moved, &levels[current], -1.0);
                add(&mut moved, contribution, 1.0);
                let s = goal.score(&moved);
                if better(&s, best.as_ref().map_or(&score, |(_, b, _)| b)) {
                    best = Some((k, s, moved));
                }
            }
            if let Some((k, s, moved)) = best {
                choice[e] = k;
                (score, totals) = (s, moved);
                converged = false;
            }
        }
    }
    let score = goal.score(&t.joint(&choice));
    Ascent {
        choice,
        score,
        passes,
        converged,
    }
}

/// Random totals over entities with one to six levels each, live anywhere among them.
fn random_table(seed: u64) -> Table {
    let mut r = Rng::stream(seed, "ascent");
    let mut below = |n: usize| (r.uniform() * n as f64) as usize;
    let (entities, scenarios) = (2 + below(6), 1 + below(30) as u32);
    let sizes: Vec<usize> = (0..entities).map(|_| 1 + below(6)).collect();
    let live = sizes.iter().map(|&n| below(n)).collect();
    let mut one = || {
        let cell = |r: &mut Rng| {
            BTreeMap::from([
                ("profit".to_string(), r.gauss(10.0, 40.0)),
                ("spend".to_string(), r.uniform() * 7.0),
            ])
        };
        (0..scenarios).map(|s| (s, cell(&mut r))).collect()
    };
    let per_entity = (sizes.iter())
        .map(|&n| (0..n).map(|_| one()).collect())
        .collect();
    Table { per_entity, live }
}

/// The packed ascent takes the map-based one's every step: the same levels, passes and
/// score bits, for each kind of goal, from feasible and infeasible starts. Stopped after one
/// pass too, where the reported score must be the rebuilt totals' and not the running ones'.
#[test]
fn the_packed_ascent_matches_the_maps_bit_for_bit() {
    let minimize = GoalSpec {
        maximize: None,
        minimize: Some("p90(spend)".into()),
    };
    let goals = [
        goal("mean(profit)", &[]),
        goal("p10(profit)", &[]),
        goal("mean(profit) / mean(spend)", &[]),
        Goal::compile(&minimize, &[], &["profit".into(), "spend".into()]).unwrap(),
        goal("p50(profit)", &["p95(spend) <= 12", "mean(profit) >= 5"]),
    ];
    let (mut unconverged, mut infeasible_starts) = (0, 0);
    for seed in 0..60 {
        let t = random_table(seed);
        for (i, g) in goals.iter().enumerate() {
            infeasible_starts += u32::from(!g.score(&t.joint(&t.live)).feasible);
            for limit in [1, MAX_PASSES] {
                let packed = ascend_within(&t.pack(g), g, limit);
                unconverged += u32::from(!packed.converged);
                // `Debug` prints the shortest text that reads back to the same f64, so equal
                // text is equal bits.
                let maps = ascend_on_maps(&t, g, limit);
                let (packed, maps) = (format!("{packed:?}"), format!("{maps:?}"));
                assert_eq!(packed, maps, "seed {seed}, goal {i}, limit {limit}");
            }
        }
    }
    assert!(unconverged > 50 && infeasible_starts > 20);
}
