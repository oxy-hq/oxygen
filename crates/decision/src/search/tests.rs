use std::collections::{BTreeMap, BTreeSet};

use super::*;
use crate::Rng;
use crate::spec::{GoalSpec, ParameterSpec};

type Totals = BTreeMap<u32, BTreeMap<String, f64>>;

mod levels;
mod trace;

fn number(
    min: f64,
    max: f64,
    step: Option<f64>,
    default: f64,
    max_step: Option<f64>,
) -> ParameterSpec {
    ParameterSpec::Number {
        min,
        max,
        step,
        default,
        max_step,
    }
}

fn int(min: i64, max: i64, default: i64) -> ParameterSpec {
    ParameterSpec::Int {
        min,
        max,
        default,
        max_step: None,
    }
}

fn params(ps: Vec<(&str, ParameterSpec)>) -> BTreeMap<String, ParameterSpec> {
    ps.into_iter().map(|(k, p)| (k.to_string(), p)).collect()
}

fn cand(vs: &[(&str, f64)]) -> Candidate {
    vs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
}

fn goal(maximize: &str, constraints: &[&str]) -> Goal {
    let cs: Vec<String> = constraints.iter().map(|s| s.to_string()).collect();
    let spec = GoalSpec {
        maximize: Some(maximize.into()),
        minimize: None,
    };
    Goal::compile(&spec, &cs, &["m".to_string()]).unwrap()
}

fn spec(budget: usize, method: SearchMethod) -> SearchSpec {
    SearchSpec {
        budget,
        method,
        top_k: 5,
    }
}

/// The fbm example: 11 × 7 × 2 = 154 candidates.
fn fbm_space(baseline: &Candidate) -> ParameterSpace {
    let ps = params(vec![
        ("fbmSharePct", number(50.0, 100.0, Some(5.0), 75.0, None)),
        ("coverMinDays", int(1, 7, 3)),
        ("allowZero", ParameterSpec::Bool { default: false }),
    ]);
    ParameterSpace::new(&ps, baseline)
}

/// Four ints 0..=9: a 10^4 space.
fn wide_space() -> (ParameterSpace, Candidate) {
    let ps = params(vec![
        ("a", int(0, 9, 4)),
        ("b", int(0, 9, 4)),
        ("c", int(0, 9, 4)),
        ("d", int(0, 9, 4)),
    ]);
    let baseline = cand(&[("a", 4.0), ("b", 4.0), ("c", 4.0), ("d", 4.0)]);
    (ParameterSpace::new(&ps, &baseline), baseline)
}

/// Drive a search to the end, scoring each (candidate, scenario) with `f` into metric
/// `m`. Returns the result, every record call in order, and every batch's shape.
struct Run {
    result: SearchResult,
    records: Vec<(usize, Totals)>,
    batches: Vec<(usize, Vec<u32>)>,
}

fn drive(mut search: Search, f: &dyn Fn(&Candidate, u32) -> f64) -> Run {
    let (mut records, mut batches) = (vec![], vec![]);
    while let Some(batch) = search.next_batch() {
        batches.push((batch.candidates.len(), batch.scenarios.clone()));
        for &id in &batch.candidates {
            let c = search.candidate(id).clone();
            let totals: Totals = batch
                .scenarios
                .iter()
                .map(|&s| (s, BTreeMap::from([("m".to_string(), f(&c, s))])))
                .collect();
            records.push((id, totals.clone()));
            search.record(id, totals);
        }
    }
    Run {
        result: search.finish(),
        records,
        batches,
    }
}

/// Common noise per scenario plus a little idiosyncratic noise per candidate.
fn noise(c: &Candidate, s: u32, sd_common: f64, sd_own: f64) -> f64 {
    let key: Vec<String> = c.values().map(|v| v.to_string()).collect();
    let common = Rng::stream(7, &format!("noise/{s}")).gauss(0.0, sd_common);
    let own = Rng::stream(7, &format!("noise/{s}/{}", key.join("/"))).gauss(0.0, sd_own);
    common + own
}

fn sum(c: &Candidate) -> f64 {
    c.values().sum()
}

#[test]
fn auto_grids_a_small_space() {
    let baseline = fbm_space(&Candidate::new()).defaults();
    let space = fbm_space(&baseline);
    let g = goal("mean(m)", &[]);
    let search = Search::new(
        &space,
        baseline.clone(),
        &spec(200, SearchMethod::Auto),
        Draws {
            scenarios: 30,
            seed: 42,
        },
        g,
    );
    let run = drive(search, &|c, s| sum(c) + noise(c, s, 1.0, 0.0));
    assert_eq!(run.batches, vec![(154, (0..30).collect())]);
    assert_eq!(run.result.evaluated.len(), 154);
    assert!(
        run.result
            .evaluated
            .iter()
            .all(|e| e.scenarios_scored == 30)
    );
    let base = run
        .result
        .evaluated
        .iter()
        .find(|e| e.id == run.result.baseline);
    assert_eq!(base.map(|e| &e.candidate), Some(&baseline));
    assert_eq!(run.result.top_k.len(), 5);
}

#[test]
fn halving_keeps_the_baseline_to_the_end() {
    let (space, baseline) = wide_space();
    let g = goal("mean(m)", &[]);
    let search = Search::new(
        &space,
        baseline.clone(),
        &spec(64, SearchMethod::Auto),
        Draws {
            scenarios: 500,
            seed: 42,
        },
        g,
    );
    let run = drive(search, &|c, s| sum(c) + noise(c, s, 1.0, 0.1));
    assert_eq!(run.batches[0], (64, (0..20).collect()));
    let base = run
        .result
        .evaluated
        .iter()
        .find(|e| e.id == run.result.baseline)
        .unwrap();
    assert_eq!(base.candidate, baseline);
    assert_eq!(base.scenarios_scored, 500);
    assert_ne!(run.result.top_k[0], run.result.baseline);
    assert_eq!(run.result.evaluated.len(), 64);
}

#[test]
fn halving_never_rescores_a_scenario() {
    let (space, baseline) = wide_space();
    let g = goal("mean(m)", &[]);
    let search = Search::new(
        &space,
        baseline,
        &spec(64, SearchMethod::Halving),
        Draws {
            scenarios: 500,
            seed: 42,
        },
        g,
    );
    let run = drive(search, &|c, s| sum(c) + noise(c, s, 1.0, 0.1));
    let mut seen = BTreeSet::new();
    for (id, totals) in &run.records {
        assert!(!totals.is_empty());
        for s in totals.keys() {
            assert!(
                seen.insert((*id, *s)),
                "candidate {id} scored twice on scenario {s}"
            );
        }
    }
    assert!(run.batches.len() > 1);
}

#[test]
fn halving_finds_the_planted_best() {
    let ps = params(vec![
        ("x", number(0.0, 1.0, Some(0.05), 0.2, None)),
        ("y", int(0, 9, 0)),
        ("z", int(0, 9, 0)),
    ]);
    let space = ParameterSpace::new(&ps, &Candidate::new());
    let baseline = space.defaults();
    let g = goal("mean(m)", &[]);
    let search = Search::new(
        &space,
        baseline,
        &spec(64, SearchMethod::Auto),
        Draws {
            scenarios: 500,
            seed: 42,
        },
        g,
    );
    let run = drive(search, &|c, s| {
        -(c["x"] - 0.7).powi(2) + noise(c, s, 0.05, 0.002)
    });
    let best = &run.result.evaluated[0];
    assert_eq!(run.result.top_k[0], best.id);
    assert!(
        (best.candidate["x"] - 0.7).abs() <= 0.05 + 1e-9,
        "winner x = {}",
        best.candidate["x"]
    );
}

#[test]
fn no_feasible_candidate_keeps_everyone_marked() {
    let (space, baseline) = wide_space();
    let g = goal("mean(m)", &["p95(m) > 1000"]);
    let search = Search::new(
        &space,
        baseline.clone(),
        &spec(64, SearchMethod::Auto),
        Draws {
            scenarios: 500,
            seed: 42,
        },
        g,
    );
    let run = drive(search, &|c, s| sum(c) + noise(c, s, 1.0, 0.1));
    let r = &run.result;
    assert_eq!(r.evaluated.len(), 64);
    assert!(r.top_k.is_empty());
    assert!(
        r.evaluated
            .iter()
            .any(|e| e.id == r.baseline && e.candidate == baseline)
    );
    for e in &r.evaluated {
        assert!(!e.score.feasible);
        assert_eq!(e.score.violations.len(), 1);
        assert_eq!(e.score.violations[0].constraint, "p95(m) > 1000");
        assert!(e.score.violations[0].margin.unwrap() > 0.0);
    }
}

#[test]
fn same_seed_same_search() {
    let (space, baseline) = wide_space();
    let run = |seed: u64| {
        let g = goal("mean(m)", &[]);
        let search = Search::new(
            &space,
            baseline.clone(),
            &spec(64, SearchMethod::Auto),
            Draws {
                scenarios: 500,
                seed: seed,
            },
            g,
        );
        drive(search, &|c, s| sum(c) + noise(c, s, 1.0, 0.1)).result
    };
    let (a, b) = (run(42), run(42));
    assert_eq!(a, b);
    let ids = |r: &SearchResult| r.evaluated.iter().map(|e| e.id).collect::<Vec<_>>();
    assert_eq!(ids(&a), ids(&b));
    let set = |r: &SearchResult| {
        r.evaluated
            .iter()
            .map(|e| e.candidate.values().map(|v| *v as i64).collect::<Vec<_>>())
            .collect::<BTreeSet<_>>()
    };
    assert_ne!(set(&a), set(&run(43)));
}

#[test]
fn replaying_records_resumes_the_search() {
    let (space, baseline) = wide_space();
    let fresh = || {
        let g = goal("mean(m)", &[]);
        Search::new(
            &space,
            baseline.clone(),
            &spec(64, SearchMethod::Auto),
            Draws {
                scenarios: 500,
                seed: 42,
            },
            g,
        )
    };
    let f = |c: &Candidate, s: u32| sum(c) + noise(c, s, 1.0, 0.1);
    let full = drive(fresh(), &f);

    // Everything replayed: nothing left to do, same result.
    let mut replayed = fresh();
    for (id, t) in full.records.clone() {
        replayed.record(id, t);
    }
    assert!(replayed.next_batch().is_none());
    assert_eq!(replayed.finish(), full.result);

    // Half replayed: the rest is issued, never what was already recorded.
    let mut half = fresh();
    let done = full.records.len() / 2;
    for (id, t) in full.records[..done].iter().cloned() {
        half.record(id, t);
    }
    let rest = drive(half, &f);
    assert_eq!(rest.records, full.records[done..].to_vec());
    assert_eq!(rest.result, full.result);
}

#[test]
fn a_partial_baseline_is_completed_from_the_space() {
    let partial = cand(&[("fbmSharePct", 80.0)]);
    let space = fbm_space(&partial);
    let completed = cand(&[
        ("fbmSharePct", 80.0),
        ("coverMinDays", 3.0),
        ("allowZero", 0.0),
    ]);
    let g = goal("mean(m)", &[]);
    let grid = Search::new(
        &space,
        partial,
        &spec(200, SearchMethod::Grid),
        Draws {
            scenarios: 10,
            seed: 42,
        },
        g.clone(),
    );
    assert_eq!(grid.candidate(0), &completed);
    let keys: BTreeSet<Vec<u64>> = (0..grid.candidates.len())
        .map(|id| grid.candidate(id).values().map(|v| v.to_bits()).collect())
        .collect();
    assert_eq!(grid.candidates.len(), 154);
    assert_eq!(keys.len(), 154);

    let (wide, full) = wide_space();
    let partial = cand(&[("a", 4.0)]);
    let halving = Search::new(
        &wide,
        partial,
        &spec(64, SearchMethod::Halving),
        Draws {
            scenarios: 500,
            seed: 42,
        },
        g,
    );
    assert_eq!(halving.candidate(0), &full);
    assert_eq!(halving.candidates.len(), 64);
    assert!((1..64).all(|id| halving.candidate(id) != &full && halving.candidate(id).len() == 4));
}

/// DE-10: a cut keeps the top `ceil((n - 1) / 2)` non-baseline survivors, then the baseline.
/// Keeping `ceil(n / 2)` and re-adding a cut baseline left three survivors round after round
/// once `top_k` was under three. Here the baseline scores worst every round: 8 survivors cut
/// to 4 + baseline, then 2 + baseline, then 1 + baseline, which the last round completes.
#[test]
fn halving_shrinks_to_one_beside_a_losing_baseline() {
    let (space, baseline) = wide_space();
    let search = Search::new(
        &space,
        baseline.clone(),
        &SearchSpec {
            budget: 8,
            method: SearchMethod::Halving,
            top_k: 1,
        },
        Draws {
            scenarios: 500,
            seed: 42,
        },
        goal("mean(m)", &[]),
    );
    // Distance from the baseline: the baseline is the worst candidate on every scenario.
    let far = |c: &Candidate| c.iter().map(|(k, v)| (v - baseline[k]).abs()).sum::<f64>();
    let run = drive(search, &|c, s| far(c) + noise(c, s, 0.01, 0.001));
    let sizes: Vec<usize> = run.batches.iter().map(|(n, _)| *n).collect();
    assert_eq!(sizes, [8, 5, 3, 2], "survivors per round");
    let finished: Vec<&Evaluated> = (run.result.evaluated.iter())
        .filter(|e| e.scenarios_scored == 500)
        .collect();
    assert_eq!(finished.len(), 2, "the winner and the baseline");
    assert!(finished.iter().any(|e| e.id == run.result.baseline));
    assert_eq!(run.result.top_k.len(), 1);
}
