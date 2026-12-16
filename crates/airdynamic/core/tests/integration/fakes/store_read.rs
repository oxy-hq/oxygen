//! The fake store's readers over committed runs: newest-wins per design §10.2's logical keys,
//! `decisions` as every version.

use super::select::{push_decision, push_obs, push_prediction, push_state};
use super::store::Appended;
use oxy_airdynamic::batch::{
    DecisionBatch, FeatureId, ObservationBatch, PredictionBatch, SeriesKey, StateBatch, TargetId,
};
use oxy_airdynamic::ports::store::{Prior, ReadScope, ScoredVersion, StateQuery};
use oxy_airdynamic_wire::codes::{CensorKind, PredictionSource};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Visible<'a> = Vec<&'a Appended>;

/// A row's place: (run index in the visible list, batch index, row).
type At = (usize, usize, usize);

fn in_range(x: i64, lo: i64, hi: i64) -> bool {
    lo <= x && x <= hi
}

/// Keeps `cand` under `key` when its order `o` beats the kept one (newest wins).
fn keep_newest<K: Ord, O: Ord>(m: &mut BTreeMap<K, (O, At)>, key: K, o: O, at: At) {
    match m.get(&key) {
        Some((kept, _)) if *kept >= o => {}
        _ => {
            m.insert(key, (o, at));
        }
    }
}

/// `prior`'s observation, decision, prediction, score and state fields (support is the
/// caller's).
pub(super) fn prior(runs: &Visible<'_>, s: &ReadScope) -> Prior {
    let (from, to) = (s.window.from, s.window.to);
    let (observations, first_settled) = observations(runs, s);
    let predictions = newest_predictions(runs, |a, p, i| {
        let warehouse = a.run.source == PredictionSource::Warehouse
            && in_range(
                p.issued_at[i],
                s.warehouse_issued_from_us,
                s.warehouse_issued_to_us,
            );
        in_range(p.t[i], from, to) || warehouse
    });
    let state = prior_state(runs, s, &observations, &predictions);
    Prior {
        entity_first_t: entity_first_t(runs),
        decisions: decisions(runs, |d, i| in_range(d.t[i], from, to)),
        scored: scored(runs, s.obs_from, to),
        observations,
        first_settled,
        predictions,
        state,
        support: vec![],
    }
}

/// One row per key with `t ∈ [obs_from, to]`: the newest version, and, in its own batch, the
/// earliest settled version of each `first_seen` key that has one (each by (`observed_at`,
/// `written_at`, `run_id`)).
fn observations(runs: &Visible<'_>, s: &ReadScope) -> (ObservationBatch, ObservationBatch) {
    let (from, to) = (s.obs_from, s.window.to);
    let mut best = BTreeMap::new();
    let mut first_settled = BTreeMap::new();
    for (r, a) in runs.iter().enumerate() {
        let o = &a.observations;
        for i in (0..o.len()).filter(|&i| in_range(o.t[i], from, to)) {
            let key = (o.target[i].clone(), o.series[i].clone(), o.t[i]);
            let order = (o.observed_at[i], a.run.written_at_us, a.run.run_id.clone());
            if s.first_seen.contains(&o.target[i]) && o.kind[i] != CensorKind::Unsettled {
                keep_earliest(&mut first_settled, key.clone(), order.clone(), (r, 0, i));
            }
            keep_newest(&mut best, key, order, (r, 0, i));
        }
    }
    let batch = |m: BTreeMap<_, (_, At)>| {
        let mut out = ObservationBatch::default();
        for (_, (r, _, i)) in m.into_values() {
            push_obs(&mut out, &runs[r].observations, i);
        }
        out
    };
    (batch(best), batch(first_settled))
}

/// Keeps `cand` under `key` when its order `o` is earlier than the kept one.
fn keep_earliest<K: Ord, O: Ord>(m: &mut BTreeMap<K, (O, At)>, key: K, o: O, at: At) {
    match m.get(&key) {
        Some((kept, _)) if *kept <= o => {}
        _ => {
            m.insert(key, (o, at));
        }
    }
}

fn entity_first_t(runs: &Visible<'_>) -> BTreeMap<(TargetId, SeriesKey), i64> {
    let mut first = BTreeMap::new();
    for a in runs {
        let o = &a.observations;
        for i in 0..o.len() {
            let slot = first
                .entry((o.target[i].clone(), o.series[i].clone()))
                .or_insert(o.t[i]);
            *slot = (*slot).min(o.t[i]);
        }
    }
    first
}

/// Every committed version that `keep` accepts, sorted by (series, t, action, recorded_at,
/// the run's `written_at`, run_id).
pub(super) fn decisions(
    runs: &Visible<'_>,
    keep: impl Fn(&DecisionBatch, usize) -> bool,
) -> DecisionBatch {
    let mut rows = Vec::new();
    for (r, a) in runs.iter().enumerate() {
        let d = &a.decisions;
        for i in (0..d.len()).filter(|&i| keep(d, i)) {
            let key = (
                d.series[i].clone(),
                d.t[i],
                d.action[i].clone(),
                d.recorded_at[i],
            );
            rows.push((key, a.run.written_at_us, a.run.run_id.clone(), r, i));
        }
    }
    rows.sort();
    let mut out = DecisionBatch::default();
    for (.., r, i) in rows {
        push_decision(&mut out, &runs[r].decisions, i);
    }
    out
}

/// The newest version (`recorded_at`, then the run's `written_at`, then `run_id`) of each
/// prediction `keep` accepts, one batch per level grid, grids and rows in ascending order.
pub(super) fn newest_predictions(
    runs: &Visible<'_>,
    keep: impl Fn(&Appended, &PredictionBatch, usize) -> bool,
) -> Vec<PredictionBatch> {
    let mut best = BTreeMap::new();
    for (r, a) in runs.iter().enumerate() {
        for (b, p) in a.predictions.iter().enumerate() {
            for i in (0..p.len()).filter(|&i| keep(a, p, i)) {
                let order = (p.recorded_at[i], a.run.written_at_us, a.run.run_id.clone());
                keep_newest(&mut best, p.id[i], order, (r, b, i));
            }
        }
    }
    let mut grids: BTreeMap<Vec<u64>, PredictionBatch> = BTreeMap::new();
    for (_, (r, b, i)) in best.into_values() {
        let src = &runs[r].predictions[b];
        let bits = src.levels.iter().map(|l| l.to_bits()).collect();
        let dst = grids.entry(bits).or_insert_with(|| PredictionBatch {
            levels: src.levels.clone(),
            ..PredictionBatch::default()
        });
        push_prediction(dst, src, i);
    }
    grids.into_values().collect()
}

/// The winning score row per prediction, over score rows with `t ∈ [from, to]`:
/// `obs_observed_at`, then `scored_at` (the run's `written_at_us`), then `run_id`, newest first.
fn score_winners(runs: &Visible<'_>, from: i64, to: i64) -> BTreeMap<[u8; 16], At> {
    let mut best = BTreeMap::new();
    for (r, a) in runs.iter().enumerate() {
        let s = &a.scores;
        for i in (0..s.len()).filter(|&i| in_range(s.t[i], from, to)) {
            let order = (
                s.obs_observed_at[i],
                a.run.written_at_us,
                a.run.run_id.clone(),
            );
            keep_newest(&mut best, s.prediction[i], order, (r, 0, i));
        }
    }
    best.into_iter().map(|(id, (_, at))| (id, at)).collect()
}

/// The winning score's observation and prediction versions per prediction
/// ([`score_winners`]), retractions included.
fn scored(runs: &Visible<'_>, from: i64, to: i64) -> BTreeMap<[u8; 16], ScoredVersion> {
    score_winners(runs, from, to)
        .into_iter()
        .map(|(id, (r, _, i))| {
            let s = &runs[r].scores;
            let v = ScoredVersion {
                obs_version: s.obs_version[i],
                pred_recorded_at: s.pred_recorded_at[i],
            };
            (id, v)
        })
        .collect()
}

/// The winning score's kind and `obs_version` per prediction, over every `t`: a reader drops
/// the ids whose winner is `closed` (a retraction).
pub(super) fn winning_scores(runs: &Visible<'_>) -> BTreeMap<[u8; 16], (CensorKind, [u8; 16])> {
    score_winners(runs, i64::MIN, i64::MAX)
        .into_iter()
        .map(|(id, (r, _, i))| {
            let s = &runs[r].scores;
            (id, (s.kind[i], s.obs_version[i]))
        })
        .collect()
}

/// Newest version per (series, t, feature), in key order.
fn newest_state(runs: &Visible<'_>) -> StateBatch {
    let mut best = BTreeMap::new();
    for (r, a) in runs.iter().enumerate() {
        let s = &a.state;
        for i in 0..s.len() {
            let key = (s.series[i].clone(), s.t[i], s.feature[i].clone());
            keep_newest(
                &mut best,
                key,
                (a.run.written_at_us, a.run.run_id.clone()),
                (r, 0, i),
            );
        }
    }
    let mut out = StateBatch::default();
    for (_, (r, _, i)) in best.into_values() {
        push_state(&mut out, &runs[r].state, i);
    }
    out
}

/// Per feature of `series` (all, or those in `features`), the row with the latest `t` among
/// those available at or before `as_of`.
fn as_of(
    all: &StateBatch,
    series: &SeriesKey,
    at: i64,
    features: Option<&[FeatureId]>,
) -> Vec<usize> {
    let mut best: BTreeMap<&FeatureId, usize> = BTreeMap::new();
    let rows = (0..all.len()).filter(|&i| {
        all.series[i] == *series
            && all.available_at[i] <= at
            && features.is_none_or(|f| f.contains(&all.feature[i]))
    });
    for i in rows {
        let slot = best.entry(&all.feature[i]).or_insert(i);
        if all.t[i] >= all.t[*slot] {
            *slot = i;
        }
    }
    best.into_values().collect()
}

fn pick(all: &StateBatch, rows: impl IntoIterator<Item = usize>) -> StateBatch {
    let mut out = StateBatch::default();
    for i in rows {
        push_state(&mut out, all, i);
    }
    out
}

/// State at each returned prediction's `issued_at`, every key with `t` in the window, and every
/// value of the window's series available over the warehouse issue range (P21); one row per key,
/// its newest version.
fn prior_state(
    runs: &Visible<'_>,
    s: &ReadScope,
    obs: &ObservationBatch,
    predictions: &[PredictionBatch],
) -> StateBatch {
    let all = newest_state(runs);
    let mut rows = BTreeSet::new();
    let mut window_series: BTreeSet<&SeriesKey> = obs.series.iter().collect();
    for p in predictions {
        window_series.extend(p.series.iter());
        for i in 0..p.len() {
            rows.extend(as_of(&all, &p.series[i], p.issued_at[i], None));
        }
    }
    rows.extend((0..all.len()).filter(|&i| in_range(all.t[i], s.window.from, s.window.to)));
    rows.extend((0..all.len()).filter(|&i| {
        window_series.contains(&all.series[i])
            && in_range(
                all.available_at[i],
                s.warehouse_issued_from_us,
                s.warehouse_issued_to_us,
            )
    }));
    pick(&all, rows)
}

/// One `as_of` pick per (`series[i]`, `as_of_us[i]`), in query order.
pub(super) fn state_at(runs: &Visible<'_>, q: &StateQuery) -> StateBatch {
    let all = newest_state(runs);
    let rows = q
        .series
        .iter()
        .zip(&q.as_of_us)
        .flat_map(|(s, &at)| as_of(&all, s, at, Some(&q.features)));
    pick(&all, rows.collect::<Vec<_>>())
}
