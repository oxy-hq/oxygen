//! L3, scoring (design §11.2 step 6): stale re-score, references, entity coverage and
//! concentration, occurrence and hurdle. `score` is pure, so every input is built by hand.

use oxy_airdynamic::batch::{
    ModelRef, ObservationBatch, PredictionBatch, RunStamp, ScoreBatch, SeriesKey, TargetId,
};
use oxy_airdynamic::observation::L1Out;
use oxy_airdynamic::ports::control::CompiledWorld;
use oxy_airdynamic::ports::store::{Prior, ScoredVersion, Window};
use oxy_airdynamic::prediction::L2Out;
use oxy_airdynamic::rows::ScoreLevels;
use oxy_airdynamic::scoring::{L3Call, L3Out, score};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, CoverState, LevelMetric, WorldKind};
use oxy_airdynamic_wire::hash::{seed_for, unit_uniform};
use oxy_airdynamic_wire::ids::{PredictionKey, obs_version, prediction_id};
use oxy_airdynamic_wire::world::parse_world;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

const TOY: &str = r#"
name: toy
module: ./toy.world.ts
stages:
  - name: daily
    grain: { entity: stores.store, time: sales.day, step: day }
    group: stores.region
    season: 2
targets:
  - { name: units, stage: daily, actual: sales.units, support: [0, .inf], value_weight: items.margin }
  - { name: sold, stage: daily, actual: sales.any, support: [0, 1], kind: occurrence }
  - { name: size, stage: daily, actual: sales.size, support: [0, .inf], given: sold }
  - { name: asks, stage: daily, actual: po.requested, support: [0, .inf], first_seen: true }
producers:
  - name: pusher
    source: push
    targets: [units, sold, size, asks]
  - name: vendor
    source: warehouse
    target: units
    rows: [vf.p50]
    issued_at: vf.issued_at
    model_version: vf.model_version
scoring:
  schedule: "0 5 * * *"
  observation_lag: 1d
  settle_after: 2d
  coverage: [0.8]
  references: [zero, seasonal_naive]
  horizons: [1]
"#;

const DAY_US: i64 = 86_400_000_000;
const HOUR_US: i64 = 3_600_000_000;
const TOL: f64 = 1e-12;
const LEVELS: [f64; 3] = [0.1, 0.5, 0.9];
const PUSHER_Q: [f64; 3] = [10.0, 20.0, 40.0];
/// §8.2's default grid: the references' levels.
const GRID: [f64; 9] = [0.05, 0.10, 0.15, 0.25, 0.5, 0.75, 0.85, 0.90, 0.95];
/// `observed_at` of every committed observation unless a test says otherwise.
const OLD: i64 = 1_000;
/// L1's `now_us`: what it stamps new versions with.
const NOW: i64 = 2_000;

fn world() -> CompiledWorld {
    CompiledWorld {
        def: parse_world(TOY).unwrap(),
        revision: Arc::from("rev-1"),
        schema_hash: [0; 16],
    }
}

fn stamp() -> RunStamp {
    RunStamp {
        revision: "rev-1".into(),
        module_build: "build-1".into(),
        kernel: Arc::from("test"),
        world_kind: WorldKind::Real,
    }
}

/// The toy window: `[100, 105]`, settled through 104.
fn window() -> Window {
    Window {
        from: 100,
        to: 105,
        settled_through: 104,
    }
}

fn series(target: &str, entity: &str) -> SeriesKey {
    SeriesKey::new("toy", target, entity)
}

fn model(producer: &str) -> ModelRef {
    ModelRef {
        model_id: uuid::Uuid::from_u128(7),
        family: Arc::from(producer),
        version: Arc::from("v1"),
        config_hash: Arc::from("c1"),
    }
}

/// The id of `producer`'s prediction of (target, entity, t), issued the day before at noon.
fn pid(producer: &str, target: &str, entity: &str, t: i64) -> [u8; 16] {
    let s = series(target, entity);
    prediction_id(&PredictionKey {
        world: "toy",
        world_kind: WorldKind::Real,
        target,
        series_key: &s.0,
        producer,
        model_version: "v1",
        config_hash: "c1",
        issued_at_us: issued(t),
        target_step: t,
    })
}

fn issued(t: i64) -> i64 {
    (t - 1) * DAY_US + 12 * HOUR_US
}

/// A reference row's id (P9).
fn ref_id(family: &str, target: &str, entity: &str, t: i64) -> [u8; 16] {
    let s = series(target, entity);
    prediction_id(&PredictionKey {
        world: "toy",
        world_kind: WorldKind::Real,
        target,
        series_key: &s.0,
        producer: family,
        model_version: "1",
        config_hash: "",
        issued_at_us: t * DAY_US,
        target_step: t,
    })
}

/// One prediction row: quantiles `q` at `levels`, or an occurrence `prob` when `levels` is empty.
struct P<'a> {
    producer: &'a str,
    target: &'a str,
    entity: &'a str,
    t: i64,
    levels: &'a [f64],
    q: &'a [f64],
    point: Option<f64>,
    prob: Option<f64>,
}

impl<'a> P<'a> {
    fn pusher(target: &'a str, entity: &'a str, t: i64) -> Self {
        P {
            producer: "pusher",
            target,
            entity,
            t,
            levels: &LEVELS,
            q: &PUSHER_Q,
            point: None,
            prob: None,
        }
    }
}

fn preds(rows: &[P]) -> PredictionBatch {
    let mut b = PredictionBatch {
        levels: rows.first().map_or(vec![], |r| r.levels.to_vec()),
        ..PredictionBatch::default()
    };
    for r in rows {
        b.id.push(pid(r.producer, r.target, r.entity, r.t));
        b.series.push(series(r.target, r.entity));
        b.target.push(TargetId::from(r.target));
        b.t.push(r.t);
        b.issued_at.push(issued(r.t));
        b.recorded_at.push(issued(r.t));
        b.horizon.push(1);
        b.producer.push(model(r.producer));
        b.q.extend_from_slice(r.q);
        b.point.push(r.point);
        b.epistemic_sd.push(None);
        b.prob.push(r.prob);
        b.backfill.push(false);
        b.support_violation.push(0);
    }
    b.check_shape().unwrap();
    b
}

fn vendor(entity: &str, t: i64) -> PredictionBatch {
    preds(&[P {
        producer: "vendor",
        target: "units",
        entity,
        t,
        levels: &[0.5],
        q: &[20.0],
        point: None,
        prob: None,
    }])
}

fn push_obs(b: &mut ObservationBatch, o: (&str, &str, i64, f64, f64, CensorKind), at: i64) {
    let (target, entity, t, lo, hi, kind) = o;
    b.series.push(series(target, entity));
    b.target.push(TargetId::from(target));
    b.t.push(t);
    b.lo.push(lo);
    b.hi.push(hi);
    b.kind.push(kind);
    b.obs_version.push(obs_version(lo, hi, kind));
    b.observed_at.push(at);
}

fn exact(target: &'static str, entity: &'static str, t: i64, y: f64) -> Obs {
    (target, entity, t, y, y, CensorKind::Exact)
}

type Obs = (&'static str, &'static str, i64, f64, f64, CensorKind);

fn obs_at(rows: &[Obs], at: i64) -> ObservationBatch {
    let mut b = ObservationBatch::default();
    for &o in rows {
        push_obs(&mut b, o, at);
    }
    b
}

fn l1_with(rows: &[Obs]) -> L1Out {
    L1Out {
        observations: obs_at(rows, NOW),
        ..L1Out::default()
    }
}

fn prior_with(predictions: Vec<PredictionBatch>, rows: &[Obs]) -> Prior {
    Prior {
        observations: obs_at(rows, OLD),
        predictions,
        ..Prior::default()
    }
}

fn run(prior: &Prior, l1: &L1Out, l2: &L2Out) -> L3Out {
    let (w, s, win) = (world(), stamp(), window());
    let out = score(&L3Call {
        world: &w,
        prior,
        l1,
        l2,
        stamp: &s,
        window: &win,
    })
    .unwrap();
    out.scores.check_shape().unwrap();
    out.levels.check_shape().unwrap();
    out.findings.check_shape().unwrap();
    out
}

fn row_of(s: &ScoreBatch, id: [u8; 16]) -> usize {
    s.prediction
        .iter()
        .position(|p| *p == id)
        .expect("the prediction is scored")
}

fn rows_of(s: &ScoreBatch, family: &str) -> Vec<usize> {
    (0..s.len())
        .filter(|&i| &*s.producer[i].family == family)
        .collect()
}

/// `(level, value)` of `id`'s rows of `metric`, in level order.
fn levels_of(l: &ScoreLevels, id: [u8; 16], metric: LevelMetric) -> Vec<(f64, f64)> {
    (0..l.len())
        .filter(|&i| l.prediction[i] == id && l.metric[i] == metric)
        .map(|i| (l.level[i], l.value[i]))
        .collect()
}

fn findings(out: &L3Out, check: CheckCode) -> Vec<(Option<String>, Option<f64>)> {
    let f = &out.findings;
    (0..f.len())
        .filter(|&i| f.check[i] == check)
        .map(|i| (f.producer[i].as_deref().map(String::from), f.value[i]))
        .collect()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < TOL
}

#[test]
fn stale_score_is_rescored() {
    let mut prior = prior_with(
        vec![preds(&[P::pusher("units", "A", 102)])],
        &[exact("units", "A", 102, 30.0)],
    );
    let id = pid("pusher", "units", "A", 102);
    let was = obs_version(30.0, 30.0, CensorKind::Exact);
    prior.scored.insert(id, scored_version(was, issued(102)));
    let l1 = l1_with(&[exact("units", "A", 102, 35.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let i = row_of(&out.scores, id);
    assert_eq!(
        out.scores.obs_version[i],
        obs_version(35.0, 35.0, CensorKind::Exact)
    );
    assert_eq!(out.scores.obs_observed_at[i], NOW);
    // The pusher's median is 20: an exact 35 is a residual of 15.
    assert!(close(out.scores.residual[i], 15.0));
}

#[test]
fn scored_current_is_skipped() {
    let mut prior = prior_with(
        vec![preds(&[P::pusher("units", "A", 102)])],
        &[exact("units", "A", 102, 30.0)],
    );
    let v = obs_version(30.0, 30.0, CensorKind::Exact);
    let pusher = scored_version(v, issued(102));
    prior
        .scored
        .insert(pid("pusher", "units", "A", 102), pusher);
    // A reference has one version: its `issued_at`, the target step's start.
    let reference = scored_version(v, 102 * DAY_US);
    prior
        .scored
        .insert(ref_id("ref:zero", "units", "A", 102), reference);
    prior
        .scored
        .insert(ref_id("ref:seasonal_naive", "units", "A", 102), reference);
    let out = run(&prior, &L1Out::default(), &L2Out::default());
    assert!(out.scores.is_empty(), "{:?}", out.scores.prediction);
    assert!(out.levels.is_empty());
}

#[test]
fn missing_and_closed_not_scored() {
    let prior = prior_with(
        vec![preds(&[
            P::pusher("units", "A", 101),
            P::pusher("units", "A", 102),
            P::pusher("units", "A", 103),
        ])],
        &[],
    );
    let inf = f64::INFINITY;
    let l1 = l1_with(&[
        ("units", "A", 101, -inf, inf, CensorKind::Missing),
        ("units", "A", 102, -inf, inf, CensorKind::Closed),
        exact("units", "A", 103, 20.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let ts: Vec<i64> = rows_of(&out.scores, "pusher")
        .into_iter()
        .map(|i| out.scores.t[i])
        .collect();
    assert_eq!(ts, vec![103]);
    // No reference row either: a missing or closed day has nothing to compare against.
    let refs: BTreeSet<i64> = rows_of(&out.scores, "ref:zero")
        .into_iter()
        .map(|i| out.scores.t[i])
        .collect();
    assert_eq!(refs, BTreeSet::from([103]));
}

#[test]
fn unsettled_scored_not_settled() {
    let prior = prior_with(
        vec![preds(&[
            P::pusher("units", "B", 104),
            P::pusher("units", "B", 105),
        ])],
        &[],
    );
    let l1 = l1_with(&[
        exact("units", "B", 104, 20.0),
        ("units", "B", 105, 7.0, f64::INFINITY, CensorKind::Unsettled),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let settled = row_of(s, pid("pusher", "units", "B", 104));
    let unsettled = row_of(s, pid("pusher", "units", "B", 105));
    assert!(s.settled[settled]);
    assert!(!s.settled[unsettled]);
    assert_eq!(s.kind[unsettled], CensorKind::Unsettled);
    // ȳ of `[7, ∞)` is its lower bound (P11).
    assert!(close(s.y_ref[unsettled], 7.0));
}

#[test]
fn zero_mass_row_flags_and_keeps() {
    let prior = prior_with(vec![vendor("B", 101)], &[]);
    let l1 = l1_with(&[exact("units", "B", 101, 30.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let i = row_of(s, pid("vendor", "units", "B", 101));
    assert!(s.has_dist[i]);
    assert!(s.zero_mass[i]);
    assert_eq!(s.log_score[i], Some(f64::NEG_INFINITY));
    assert!(close(s.pit_u[i].unwrap(), 1.0 - 1e-6));
    assert!(close(s.residual[i], 10.0));
    assert_eq!(s.cover.state[i], CoverState::Out);
    assert!(close(s.cover.credit[i], 0.0));
    let pin = levels_of(&out.levels, s.prediction[i], LevelMetric::Pinball);
    assert_eq!(pin.len(), 1);
    assert!(close(pin[0].1, 5.0));
}

/// The toy table's pusher rows A101–A103 (plan Task 11), with the value weight and group.
#[test]
fn toy_pusher_rows_match_hand_values() {
    let prior = prior_with(
        vec![preds(&[
            P::pusher("units", "A", 101),
            P::pusher("units", "A", 102),
            P::pusher("units", "A", 103),
        ])],
        &[],
    );
    let mut l1 = l1_with(&[
        exact("units", "A", 101, 15.0),
        ("units", "A", 102, 30.0, f64::INFINITY, CensorKind::Right),
        exact("units", "A", 103, 20.0),
    ]);
    l1.weights.insert((series("units", "A"), 101), 2.5);
    l1.groups
        .insert((series("units", "A"), 101), Arc::from("north"));
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let a101 = row_of(s, pid("pusher", "units", "A", 101));
    assert!(close(s.residual[a101], -5.0));
    assert!(close(s.pit_u[a101].unwrap(), 0.3));
    assert!(close(s.log_score[a101].unwrap(), 0.04f64.ln()));
    assert!(close(s.point[a101], 20.0));
    assert_eq!(s.value_weight[a101], Some(2.5));
    assert_eq!(s.group[a101].as_deref(), Some("north"));
    assert_eq!(s.obs_observed_at[a101], NOW);
    let pin = levels_of(&out.levels, s.prediction[a101], LevelMetric::Pinball);
    let want = [(0.1, 0.5), (0.5, 2.5), (0.9, 2.5)];
    assert!(
        pin.iter()
            .zip(want)
            .all(|(g, w)| close(g.0, w.0) && close(g.1, w.1))
    );

    let a102 = row_of(s, pid("pusher", "units", "A", 102));
    let ov = obs_version(30.0, f64::INFINITY, CensorKind::Right);
    let u = unit_uniform(seed_for(&pid("pusher", "units", "A", 102), &ov));
    assert!(close(s.pit_u[a102].unwrap(), 0.7 + u * 0.3));
    assert!(close(s.log_score[a102].unwrap(), 0.3f64.ln()));
    assert!(close(s.residual[a102], 10.0));
    assert!(close(s.cover.credit[a102], 2.0 / 3.0));
    assert_eq!(s.cover.state[a102], CoverState::Indet);
    assert_eq!(s.value_weight[a102], None);
    assert_eq!(s.group[a102], None);

    let a103 = row_of(s, pid("pusher", "units", "A", 103));
    assert!(close(s.pit_u[a103].unwrap(), 0.5));
    assert!(close(s.z[a103].unwrap(), 0.0));
    assert!(close(s.log_score[a103].unwrap(), 0.02f64.ln()));
}

#[test]
fn logged_point_beats_the_median() {
    let mut row = P::pusher("units", "A", 101);
    row.point = Some(18.0);
    let prior = prior_with(vec![preds(&[row])], &[]);
    let l1 = l1_with(&[exact("units", "A", 101, 15.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let i = row_of(&out.scores, pid("pusher", "units", "A", 101));
    assert!(close(out.scores.point[i], 18.0));
    assert!(close(out.scores.residual[i], -3.0));
}

#[test]
fn levels_match_cover() {
    let prior = prior_with(
        vec![
            preds(&[
                P::pusher("units", "A", 101),
                P::pusher("units", "A", 102),
                P::pusher("units", "A", 103),
            ]),
            vendor("B", 101),
        ],
        &[],
    );
    let l1 = l1_with(&[
        exact("units", "A", 101, 15.0),
        ("units", "A", 102, 30.0, f64::INFINITY, CensorKind::Right),
        exact("units", "A", 103, 20.0),
        exact("units", "B", 101, 30.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let (s, l) = (&out.scores, &out.levels);
    let levels = &world().def.scoring.coverage;
    let n_levels = levels.len();
    let mut with_dist = 0;
    for i in 0..s.len() {
        let rows: Vec<usize> = (0..l.len())
            .filter(|&j| l.prediction[j] == s.prediction[i] && l.metric[j] == LevelMetric::Coverage)
            .collect();
        if !s.has_dist[i] {
            assert!(
                rows.is_empty(),
                "a row with no distribution has no coverage levels"
            );
            continue;
        }
        with_dist += 1;
        assert_eq!(rows.len(), n_levels);
        for (c, &j) in rows.iter().enumerate() {
            assert_eq!(l.level[j].to_bits(), levels[c].to_bits());
            assert_eq!(
                l.value[j].to_bits(),
                s.cover.credit[i * n_levels + c].to_bits()
            );
            assert_eq!(l.state[j], Some(s.cover.state[i * n_levels + c]));
            assert_eq!(l.obs_observed_at[j], s.obs_observed_at[i]);
        }
    }
    assert_eq!(with_dist, 4);
}

#[test]
fn reference_rows_have_no_dist() {
    let prior = prior_with(vec![], &[]);
    let l1 = l1_with(&[exact("units", "A", 101, 15.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let id = ref_id("ref:zero", "units", "A", 101);
    let i = row_of(s, id);
    assert!(!s.has_dist[i]);
    assert_eq!((s.z[i], s.pit_u[i], s.log_score[i]), (None, None, None));
    assert!(!s.zero_mass[i]);
    assert_eq!(s.horizon[i], 0);
    assert_eq!(s.issued_at[i], 101 * DAY_US);
    assert!(!s.backfill[i]);
    assert!(s.producer[i].model_id.is_nil());
    assert_eq!(&*s.producer[i].version, "1");
    assert_eq!(&*s.producer[i].config_hash, "");
    assert!(close(s.residual[i], 15.0));
    assert!(close(s.point[i], 0.0));
    assert!(levels_of(&out.levels, id, LevelMetric::Coverage).is_empty());
    let pin = levels_of(&out.levels, id, LevelMetric::Pinball);
    assert_eq!(pin.len(), GRID.len());
    for ((level, v), tau) in pin.iter().zip(GRID) {
        assert_eq!(level.to_bits(), tau.to_bits());
        assert!(close(*v, 15.0 * tau), "τ = {tau}: {v}");
    }
}

#[test]
fn seasonal_naive_reads_one_season_back() {
    // t = 99 sits in [obs_from, from): read as a past value, never scored itself.
    let prior = prior_with(vec![], &[exact("units", "A", 99, 12.0)]);
    let l1 = l1_with(&[
        exact("units", "A", 101, 15.0),
        exact("units", "A", 102, 9.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let i = row_of(s, ref_id("ref:seasonal_naive", "units", "A", 101));
    assert!(close(s.point[i], 12.0));
    assert!(close(s.residual[i], 3.0));
    // A102's past (t = 100) is unknown: no seasonal row for it.
    let seasonal: Vec<i64> = rows_of(s, "ref:seasonal_naive")
        .into_iter()
        .map(|i| s.t[i])
        .collect();
    assert_eq!(seasonal, vec![101]);
    assert!(
        s.t.iter().all(|&t| t >= 100),
        "nothing before the window is scored"
    );
}

#[test]
fn occurrence_residual_is_brier_root() {
    let occ = |entity, t| P {
        producer: "pusher",
        target: "sold",
        entity,
        t,
        levels: &[],
        q: &[],
        point: None,
        prob: Some(0.2),
    };
    let prior = prior_with(
        vec![preds(&[occ("A", 101), occ("A", 102), occ("A", 103)])],
        &[],
    );
    let l1 = l1_with(&[
        exact("sold", "A", 101, 1.0),
        exact("sold", "A", 102, 0.0),
        // Neither decides the outcome: a `Missing` finding, not a score.
        ("sold", "A", 103, 0.0, 1.0, CensorKind::Interval),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let occurred = row_of(s, pid("pusher", "sold", "A", 101));
    assert!(close(s.residual[occurred], 0.8));
    assert!(close(s.residual[occurred].powi(2), 0.64));
    assert!(!s.has_dist[occurred]);
    let not = row_of(s, pid("pusher", "sold", "A", 102));
    assert!(close(s.residual[not], -0.2));
    assert!(!s.prediction.contains(&pid("pusher", "sold", "A", 103)));
    assert_eq!(findings(&out, CheckCode::Missing).len(), 1);
    // No references on an occurrence target.
    assert!(rows_of(s, "ref:zero").is_empty());
}

#[test]
fn occurrence_probability_outside_unit_is_refused() {
    let prior = prior_with(
        vec![preds(&[P {
            producer: "pusher",
            target: "sold",
            entity: "A",
            t: 101,
            levels: &[],
            q: &[],
            point: None,
            prob: Some(1.5),
        }])],
        &[],
    );
    let l1 = l1_with(&[exact("sold", "A", 101, 1.0)]);
    let (w, st, win) = (world(), stamp(), window());
    let r = score(&L3Call {
        world: &w,
        prior: &prior,
        l1: &l1,
        l2: &L2Out::default(),
        stamp: &st,
        window: &win,
    });
    assert!(r.is_err());
}

#[test]
fn hurdle_scores_only_where_occurred() {
    let prior = prior_with(
        vec![preds(&[
            P::pusher("size", "A", 101),
            P::pusher("size", "A", 102),
            P::pusher("size", "A", 103),
        ])],
        &[],
    );
    let l1 = l1_with(&[
        exact("sold", "A", 101, 1.0),
        exact("sold", "A", 102, 0.0),
        exact("size", "A", 101, 15.0),
        exact("size", "A", 102, 0.0),
        // No occurrence observation for A103.
        exact("size", "A", 103, 20.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let sized: BTreeSet<(String, i64)> = (0..s.len())
        .filter(|&i| &*s.target[i].0 == "size")
        .map(|i| (s.producer[i].family.to_string(), s.t[i]))
        .collect();
    // A102 did not occur and A103 has no occurrence observation; A101 has no past for the
    // seasonal reference.
    let want = BTreeSet::from([("pusher".to_string(), 101), ("ref:zero".to_string(), 101)]);
    assert_eq!(sized, want);
}

#[test]
fn low_coverage_finding() {
    let prior = prior_with(
        vec![
            preds(&[
                P::pusher("units", "A", 101),
                P::pusher("units", "A", 102),
                P::pusher("units", "A", 103),
            ]),
            vendor("B", 101),
        ],
        &[],
    );
    let inf = f64::INFINITY;
    let l1 = l1_with(&[
        exact("units", "A", 101, 15.0),
        ("units", "A", 102, 30.0, inf, CensorKind::Right),
        exact("units", "A", 103, 20.0),
        ("units", "A", 104, -inf, inf, CensorKind::Closed),
        exact("units", "B", 101, 30.0),
        ("units", "B", 105, 7.0, inf, CensorKind::Unsettled),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let low = findings(&out, CheckCode::LowCoverage);
    assert_eq!(
        low,
        vec![
            (Some("pusher".into()), Some(0.5)),
            (Some("vendor".into()), Some(0.5))
        ]
    );
    // Each producer covers one entity, so its top entity holds all of its units (ruling 4).
    let conc = findings(&out, CheckCode::Concentration);
    assert_eq!(
        conc,
        vec![
            (Some("pusher".into()), Some(1.0)),
            (Some("vendor".into()), Some(1.0))
        ]
    );
    let f = &out.findings;
    let pusher_conc = (0..f.len())
        .find(|&i| {
            f.check[i] == CheckCode::Concentration && f.producer[i].as_deref() == Some("pusher")
        })
        .unwrap();
    assert_eq!(f.series[pusher_conc], Some(series("units", "A")));
    assert_eq!(f.target[pusher_conc], Some(TargetId::from("units")));
}

#[test]
fn unit_share_alone_flags_low_coverage() {
    // Entity share 4/5 = 0.8 is not below the floor, but the uncovered entity holds most units.
    let entities = ["A", "B", "C", "D"];
    let rows: Vec<P> = entities
        .iter()
        .map(|e| P::pusher("units", e, 101))
        .collect();
    let prior = prior_with(vec![preds(&rows)], &[]);
    let l1 = l1_with(&[
        exact("units", "A", 101, 1.0),
        exact("units", "B", 101, 1.0),
        exact("units", "C", 101, 1.0),
        exact("units", "D", 101, 1.0),
        exact("units", "E", 101, 96.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let low = findings(&out, CheckCode::LowCoverage);
    assert!(low.contains(&(Some("pusher".into()), Some(0.8))), "{low:?}");
}

#[test]
fn warehouse_row_before_the_window_is_not_scored() {
    // A pulled row may carry `t < from` (P21); L1 has no weight, group or new version for it.
    let prior = prior_with(vec![vendor("B", 98)], &[exact("units", "B", 98, 20.0)]);
    let out = run(&prior, &L1Out::default(), &L2Out::default());
    assert!(out.scores.is_empty());
}

#[test]
fn l2_rows_are_scored_and_newest_version_wins() {
    let mut old = P::pusher("units", "A", 101);
    old.q = &[0.0, 5.0, 9.0];
    let mut newer = preds(&[P::pusher("units", "A", 101)]);
    newer.recorded_at[0] += 1;
    let prior = prior_with(vec![preds(&[old])], &[]);
    let l1 = l1_with(&[exact("units", "A", 101, 15.0)]);
    let l2 = L2Out {
        predictions: vec![newer, vendor("B", 101)],
        ..L2Out::default()
    };
    let out = run(&prior, &l1, &l2);
    let i = row_of(&out.scores, pid("pusher", "units", "A", 101));
    assert!(
        close(out.scores.point[i], 20.0),
        "the newer version's median"
    );
    assert_eq!(
        out.scores
            .prediction
            .iter()
            .filter(|p| **p == pid("pusher", "units", "A", 101))
            .count(),
        1
    );
}

#[test]
fn first_seen_scores_the_first_settled_version() {
    let id = pid("pusher", "asks", "A", 101);
    // The committed read returns the newest version and, in `first_settled`, the first
    // settled one (the store contract).
    let mut prior = prior_with(vec![preds(&[P::pusher("asks", "A", 101)])], &[]);
    push_obs(&mut prior.first_settled, exact("asks", "A", 101, 10.0), OLD);
    push_obs(
        &mut prior.observations,
        exact("asks", "A", 101, 11.0),
        OLD + 1,
    );
    let l1 = l1_with(&[exact("asks", "A", 101, 12.0)]);
    let out = run(&prior, &l1, &L2Out::default());
    let i = row_of(&out.scores, id);
    assert_eq!(
        out.scores.obs_version[i],
        obs_version(10.0, 10.0, CensorKind::Exact)
    );
    assert_eq!(out.scores.obs_observed_at[i], OLD);

    // Unsettled first: the settled version that follows it is the one scored.
    let mut prior = prior_with(vec![preds(&[P::pusher("asks", "A", 101)])], &[]);
    let unsettled = ("asks", "A", 101, 3.0, f64::INFINITY, CensorKind::Unsettled);
    push_obs(&mut prior.observations, unsettled, OLD);
    let out = run(&prior, &l1, &L2Out::default());
    let i = row_of(&out.scores, id);
    assert_eq!(
        out.scores.obs_version[i],
        obs_version(12.0, 12.0, CensorKind::Exact)
    );
}

#[test]
fn scores_are_sorted_and_stamped() {
    let prior = prior_with(
        vec![
            preds(&[P::pusher("units", "B", 101), P::pusher("units", "A", 102)]),
            vendor("A", 101),
        ],
        &[],
    );
    let l1 = l1_with(&[
        exact("units", "B", 101, 1.0),
        exact("units", "A", 102, 2.0),
        exact("units", "A", 101, 3.0),
    ]);
    let out = run(&prior, &l1, &L2Out::default());
    let s = &out.scores;
    let keys: Vec<_> = (0..s.len())
        .map(|i| {
            (
                s.target[i].clone(),
                s.series[i].clone(),
                s.t[i],
                s.prediction[i],
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert_eq!(s.stamp, stamp());
}

#[test]
fn inverted_window_scores_nothing() {
    let prior = prior_with(vec![preds(&[P::pusher("units", "A", 101)])], &[]);
    let l1 = l1_with(&[exact("units", "A", 101, 15.0)]);
    let (w, st) = (world(), stamp());
    let win = Window {
        from: 106,
        to: 105,
        settled_through: 104,
    };
    let out = score(&L3Call {
        world: &w,
        prior: &prior,
        l1: &l1,
        l2: &L2Out::default(),
        stamp: &st,
        window: &win,
    })
    .unwrap();
    assert!(out.scores.is_empty() && out.levels.is_empty() && out.findings.is_empty());
}

/// One observation of the proptest: entity, `t`, kind code and value.
type Gen = (usize, i64, u8, u8);

fn gen_obs(g: &[Gen]) -> Vec<Obs> {
    const ENTITIES: [&str; 3] = ["A", "B", "C"];
    let mut seen = BTreeSet::new();
    g.iter()
        .filter(|(e, t, ..)| seen.insert((*e, *t)))
        .map(|&(e, t, kind, v)| {
            let (y, inf) = (f64::from(v), f64::INFINITY);
            match kind {
                0 => ("units", ENTITIES[e], t, y, inf, CensorKind::Right),
                1 => ("units", ENTITIES[e], t, -inf, inf, CensorKind::Missing),
                2 => ("units", ENTITIES[e], t, y, inf, CensorKind::Unsettled),
                _ => ("units", ENTITIES[e], t, y, y, CensorKind::Exact),
            }
        })
        .collect()
}

/// A `prior.scored` entry: the observation and prediction versions scored.
fn scored_version(obs_version: [u8; 16], pred_recorded_at: i64) -> ScoredVersion {
    ScoredVersion {
        obs_version,
        pred_recorded_at,
    }
}

/// Every score row of `s` as `prior.scored`.
fn scored_from(s: &ScoreBatch) -> BTreeMap<[u8; 16], ScoredVersion> {
    (0..s.len())
        .map(|i| {
            let v = scored_version(s.obs_version[i], s.pred_recorded_at[i]);
            (s.prediction[i], v)
        })
        .collect()
}

/// One score row, every column (floats as bits), with its level rows.
#[derive(Debug, Clone, PartialEq)]
struct Full {
    id: [u8; 16],
    obs_version: [u8; 16],
    obs_observed_at: i64,
    pred_recorded_at: i64,
    /// residual, point, y_ref, value_weight, z, pit_u, log_score.
    numbers: [Option<u64>; 7],
    /// settled, has_dist, informative, zero_mass, backfill.
    flags: [bool; 5],
    kind: CensorKind,
    group: Option<Arc<str>>,
    producer: ModelRef,
    head: (u32, i64, i64, u16),
    cover: Vec<(u64, CoverState)>,
    levels: Vec<(LevelMetric, u64, u64, Option<CoverState>)>,
}

/// Every score row of `out` as a [`Full`].
fn full_rows(out: &L3Out) -> Vec<Full> {
    let (s, l) = (&out.scores, &out.levels);
    let n_cover = if s.is_empty() {
        0
    } else {
        s.cover.credit.len() / s.len()
    };
    let bits = |x: f64| Some(x.to_bits());
    (0..s.len())
        .map(|i| Full {
            id: s.prediction[i],
            obs_version: s.obs_version[i],
            obs_observed_at: s.obs_observed_at[i],
            pred_recorded_at: s.pred_recorded_at[i],
            numbers: [
                bits(s.residual[i]),
                bits(s.point[i]),
                bits(s.y_ref[i]),
                s.value_weight[i].map(f64::to_bits),
                s.z[i].map(f64::to_bits),
                s.pit_u[i].map(f64::to_bits),
                s.log_score[i].map(f64::to_bits),
            ],
            flags: [
                s.settled[i],
                s.has_dist[i],
                s.informative[i],
                s.zero_mass[i],
                s.backfill[i],
            ],
            kind: s.kind[i],
            group: s.group[i].clone(),
            producer: s.producer[i].clone(),
            head: (s.horizon[i], s.issued_at[i], s.t[i], s.support_violation[i]),
            cover: (i * n_cover..(i + 1) * n_cover)
                .map(|j| (s.cover.credit[j].to_bits(), s.cover.state[j]))
                .collect(),
            levels: (0..l.len())
                .filter(|&j| l.prediction[j] == s.prediction[i])
                .map(|j| {
                    (
                        l.metric[j],
                        l.level[j].to_bits(),
                        l.value[j].to_bits(),
                        l.state[j],
                    )
                })
                .collect(),
        })
        .collect()
}

/// Rows keyed by prediction id; panics on an id twice.
fn by_id(rows: Vec<Full>) -> BTreeMap<[u8; 16], Full> {
    let mut out = BTreeMap::new();
    for r in rows {
        assert!(
            out.insert(r.id, r).is_none(),
            "a prediction was scored twice"
        );
    }
    out
}

/// Every observation keeps its own `observed_at`, so the split and the single run agree on it.
fn stamped(rows: &[Obs]) -> ObservationBatch {
    let mut b = ObservationBatch::default();
    for (k, &o) in rows.iter().enumerate() {
        push_obs(&mut b, o, OLD + k as i64);
    }
    b
}

fn merge(a: &ObservationBatch, b: &ObservationBatch) -> ObservationBatch {
    let mut out = a.clone();
    for i in 0..b.len() {
        copy_obs(&mut out, b, i);
    }
    out
}

fn copy_obs(dst: &mut ObservationBatch, src: &ObservationBatch, i: usize) {
    dst.series.push(src.series[i].clone());
    dst.target.push(src.target[i].clone());
    dst.t.push(src.t[i]);
    dst.lo.push(src.lo[i]);
    dst.hi.push(src.hi[i]);
    dst.kind.push(src.kind[i]);
    dst.obs_version.push(src.obs_version[i]);
    dst.observed_at.push(src.observed_at[i]);
}

/// Every pusher prediction of `units` over the window for the three entities.
fn all_predictions() -> Vec<PredictionBatch> {
    let mut rows = Vec::new();
    for e in ["A", "B", "C"] {
        for t in 100..=105 {
            rows.push(P::pusher("units", e, t));
        }
    }
    vec![preds(&rows)]
}

fn split_runs(
    past: &ObservationBatch,
    first: &ObservationBatch,
    second: &ObservationBatch,
) -> Vec<Full> {
    let run1 = run(
        &Prior {
            observations: past.clone(),
            predictions: all_predictions(),
            ..Prior::default()
        },
        &L1Out {
            observations: first.clone(),
            ..L1Out::default()
        },
        &L2Out::default(),
    );
    let scored = scored_from(&run1.scores);
    let run2 = run(
        &Prior {
            observations: merge(past, first),
            predictions: all_predictions(),
            scored,
            ..Prior::default()
        },
        &L1Out {
            observations: second.clone(),
            ..L1Out::default()
        },
        &L2Out::default(),
    );
    let mut all = full_rows(&run1);
    all.extend(full_rows(&run2));
    all
}

proptest! {
    /// Observations arriving over two runs (the second's `prior.scored` built from the first's
    /// output) give the same scores as one run over all of them, and nothing is scored twice.
    /// Keys are disjoint across the runs (no restatement; `staleness` overlaps them), past
    /// values (`t < from`) are committed before both, and every observation keeps its own
    /// `observed_at`.
    #[test]
    fn split_observations_equal_one(
        window_obs in prop::collection::vec((0usize..3, 100i64..=105, 0u8..4, 0u8..40), 0..18),
        past_obs in prop::collection::vec((0usize..3, 98i64..100, 0u8..4, 0u8..40), 0..6),
        split in prop::collection::vec(any::<bool>(), 18),
    ) {
        let window_rows = gen_obs(&window_obs);
        let past = stamped(&gen_obs(&past_obs));
        let all = stamped(&window_rows);
        let pick = |keep: bool| {
            let mut b = ObservationBatch::default();
            for i in (0..all.len()).filter(|&i| split[i] == keep) {
                copy_obs(&mut b, &all, i);
            }
            b
        };
        let two = split_runs(&past, &pick(true), &pick(false));
        let one_run = run(
            &Prior {
                observations: past.clone(),
                predictions: all_predictions(),
                ..Prior::default()
            },
            &L1Out {
                observations: all.clone(),
                ..L1Out::default()
            },
            &L2Out::default(),
        );
        let ids: BTreeSet<[u8; 16]> = two.iter().map(|k| k.id).collect();
        prop_assert_eq!(ids.len(), two.len(), "a prediction was scored in both runs");
        prop_assert_eq!(by_id(two), by_id(full_rows(&one_run)));
    }
}

mod staleness;
