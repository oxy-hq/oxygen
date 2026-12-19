//! The store contract: visibility, dedupe, first-seen and idempotence over [`AirhouseStore`].

use super::fixtures::{
    Owned, PRED, WORLD, append, commit, one_decision, one_obs, one_prediction, one_score,
    one_state, run_at, run_ref, scope, series,
};
use crate::batch::{FeatureId, ObservationBatch, PredictionBatch, SeriesKey, StateBatch, TargetId};
use crate::ports::store::{
    AirhouseStore, DecisionKey, ReadScope, RunKind, RunRef, StateQuery, SupportBins,
};
use oxy_airdynamic_wire::codes::{CensorKind, WorldKind};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// What a store backend exposes to the contract beyond [`AirhouseStore`]: the support task's
/// write, which no engine port makes.
#[async_trait::async_trait]
pub trait StoreProbe: Send + Sync {
    /// Writes `bins` as the support task does, fitted and written after every earlier put.
    async fn put_support(&self, ws: Uuid, world: &str, bins: SupportBins);
}

/// What every reader returns for the contract's one key of each kind.
struct Seen {
    obs_lo: Vec<f64>,
    predictions: usize,
    decisions: usize,
    state: usize,
    by_id: usize,
    by_key: usize,
    state_at: usize,
}

async fn seen(store: &dyn AirhouseStore, ws: Uuid) -> Seen {
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    let by_id = store.predictions_by_id(ws, WORLD, &[PRED]).await.unwrap();
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    let q = StateQuery {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        series: vec![series()],
        features: vec![FeatureId::from("on_hand")],
        as_of_us: vec![5],
    };
    let state_at = store.state_at(&q).await.unwrap();
    Seen {
        obs_lo: prior.observations.lo.clone(),
        predictions: prior.predictions.iter().map(PredictionBatch::len).sum(),
        decisions: prior.decisions.len(),
        state: prior.state.len(),
        by_id: by_id.iter().map(PredictionBatch::len).sum(),
        by_key: by_key.len(),
        state_at: state_at.len(),
    }
}

/// Rows appended without a `run_commits` marker are invisible to every reader, and a later
/// uncommitted version does not hide the committed one.
pub async fn contract_uncommitted_rows_are_invisible(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let run_a = run_ref(ws, &format!("run-a-{ws}"), RunKind::Score);
    let owned = Owned {
        obs: one_obs(15.0, 100),
        state: one_state(),
        decisions: one_decision(),
        predictions: vec![one_prediction()],
        ..Owned::default()
    };
    append(&*store, &run_a, &owned).await;
    let before = seen(&*store, ws).await;
    assert!(before.obs_lo.is_empty(), "uncommitted observation visible");
    assert_eq!(
        (before.predictions, before.decisions, before.state),
        (0, 0, 0)
    );
    assert_eq!((before.by_id, before.by_key, before.state_at), (0, 0, 0));

    commit(&*store, &run_a, 1_000).await;
    let after = seen(&*store, ws).await;
    assert_eq!(after.obs_lo, vec![15.0]);
    assert_eq!((after.predictions, after.decisions, after.state), (1, 1, 1));
    assert_eq!((after.by_id, after.by_key, after.state_at), (1, 1, 1));

    let run_b = run_ref(ws, &format!("run-b-{ws}"), RunKind::Score);
    let newer = Owned {
        obs: one_obs(30.0, 200),
        ..Owned::default()
    };
    append(&*store, &run_b, &newer).await;
    assert_eq!(
        seen(&*store, ws).await.obs_lo,
        vec![15.0],
        "uncommitted newer version won"
    );
}

/// `committed` returns, for every state key with `t` in the window, its newest version (one
/// row per key), whatever its `available_at` and whether or not its series has an observation
/// or a prediction: L1 dedupes state against it and keeps a key's first `available_at`.
pub async fn contract_committed_state_covers_window_keys(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let version = |value: f64| StateBatch {
        series: vec![SeriesKey::new(WORLD, "units", "lonely")],
        t: vec![12],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![value],
        available_at: vec![5_000],
    };
    for (n, value, at) in [(1, 1.0, 10), (2, 2.0, 20)] {
        let run = run_at(ws, &format!("state-{n}-{ws}"), at);
        let owned = Owned {
            state: version(value),
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, at).await;
    }
    // The warehouse issue range is empty: only the window rule can return the key.
    let prior = store.committed(&scope(ws, 10, 20)).await.unwrap();
    let s = &prior.state;
    let rows: Vec<(f64, i64)> = (0..s.len())
        .filter(|&i| s.t[i] == 12 && s.feature[i] == FeatureId::from("on_hand"))
        .map(|i| (s.value[i], s.available_at[i]))
        .collect();
    assert_eq!(
        rows,
        vec![(2.0, 5_000)],
        "one row per key, the newest version"
    );
}

/// Observations of (`target`, A, `t`) as one batch, each `(lo, kind, observed_at)` row.
fn versions(target: &str, t: i64, rows: &[(f64, CensorKind, i64)]) -> ObservationBatch {
    let mut b = ObservationBatch::default();
    for &(lo, kind, at) in rows {
        let hi = if kind == CensorKind::Unsettled {
            f64::INFINITY
        } else {
            lo
        };
        b.series.push(SeriesKey::new(WORLD, target, "A"));
        b.target.push(TargetId::from(target));
        b.t.push(t);
        b.lo.push(lo);
        b.hi.push(hi);
        b.kind.push(kind);
        b.obs_version
            .push(oxy_airdynamic_wire::ids::obs_version(lo, hi, kind));
        b.observed_at.push(at);
    }
    b
}

fn extend_obs(dst: &mut ObservationBatch, src: ObservationBatch) {
    dst.series.extend(src.series);
    dst.target.extend(src.target);
    dst.t.extend(src.t);
    dst.lo.extend(src.lo);
    dst.hi.extend(src.hi);
    dst.kind.extend(src.kind);
    dst.obs_version.extend(src.obs_version);
    dst.observed_at.extend(src.observed_at);
}

/// One row per key of `b`, by (target, t): (lo, observed_at). Fails on a second row for a key,
/// so the map hides no row.
fn by_key(b: &ObservationBatch) -> BTreeMap<(String, i64), (f64, i64)> {
    let mut out = BTreeMap::new();
    for i in 0..b.len() {
        let key = (b.target[i].0.to_string(), b.t[i]);
        let prev = out.insert(key.clone(), (b.lo[i], b.observed_at[i]));
        assert!(prev.is_none(), "two rows for {key:?}");
    }
    out
}

fn rows(want: &[(&str, i64, f64, i64)]) -> BTreeMap<(String, i64), (f64, i64)> {
    want.iter()
        .map(|w| ((w.0.to_string(), w.1), (w.2, w.3)))
        .collect()
}

/// `committed` reads every key once, at its newest version, in `observations`, and each key of
/// a `first_seen` target that has a settled version once more, at its earliest settled version,
/// in `first_settled` (the roles are separate fields): L1 dedupes against the newest, scoring scores the first settled. Two versions
/// observed at one time are ordered by the runs' `written_at` (`asks` t = 13: the later stamp,
/// with the smaller run id, is the newest; the earlier one is the first settled).
pub async fn contract_first_seen_reads_first_settled_version(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let (u, e) = (CensorKind::Unsettled, CensorKind::Exact);
    let history = [(3.0, u, 100), (10.0, e, 200), (12.0, e, 300)];
    for (n, &row) in history.iter().enumerate() {
        let run = run_at(ws, &format!("fs-{n}-{ws}"), row.2);
        let mut obs = versions("asks", 10, &[row]);
        for (target, t, kept) in [("units", 10, row), ("asks", 11, (row.0, u, row.2))] {
            extend_obs(&mut obs, versions(target, t, &[kept]));
        }
        if n == 0 {
            extend_obs(&mut obs, versions("asks", 12, &[(7.0, e, 100)]));
        }
        let owned = Owned {
            obs,
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, row.2).await;
    }
    // A same-time restatement: one `observed_at`, the later stamp under the smaller run id.
    for (run_id, at, v) in [("fs-z", 400, 5.0), ("fs-a", 401, 6.0)] {
        let run = run_at(ws, &format!("{run_id}-{ws}"), at);
        let owned = Owned {
            obs: versions("asks", 13, &[(v, e, 400)]),
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, at).await;
    }
    let scope = ReadScope {
        first_seen: vec![TargetId::from("asks")],
        ..scope(ws, 0, 20)
    };
    let prior = store.committed(&scope).await.unwrap();
    let newest = [
        ("asks", 10, 12.0, 300),
        ("asks", 11, 12.0, 300),
        ("asks", 12, 7.0, 100),
        ("asks", 13, 6.0, 400),
        ("units", 10, 12.0, 300),
    ];
    assert_eq!(by_key(&prior.observations), rows(&newest), "newest");
    let first = [
        ("asks", 10, 10.0, 200),
        ("asks", 12, 7.0, 100),
        ("asks", 13, 5.0, 400),
    ];
    assert_eq!(by_key(&prior.first_settled), rows(&first), "first settled");
}

/// Appends and commits one score of [`PRED`] in run `name`, written at `written_at_us`.
async fn score_run(store: &dyn AirhouseStore, run: RunRef, version: [u8; 16], obs_at: i64) {
    let owned = Owned {
        scores: Some(one_score(version, obs_at)),
        ..Owned::default()
    };
    append(store, &run, &owned).await;
    commit(store, &run, run.written_at_us).await;
}

async fn winner(store: &dyn AirhouseStore, ws: Uuid) -> Option<[u8; 16]> {
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    prior.scored.get(&PRED).map(|v| v.obs_version)
}

/// Scores dedupe by `obs_observed_at`, then `scored_at` (the run's `written_at_us`), then
/// `run_id`, newest first (design §10.2, §12.6 "fresh reads"). A run that scores an older
/// observation loses even when it wrote later with the larger `run_id`; on equal observations
/// the later write wins even with the smaller `run_id`.
pub async fn contract_score_dedupe_orders_by_observation_first(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let s = &*store;
    score_run(s, run_at(ws, &format!("run-1-{ws}"), 1_000), [2; 16], 200).await;
    score_run(s, run_at(ws, &format!("run-2-{ws}"), 2_000), [1; 16], 100).await;
    assert_eq!(winner(s, ws).await, Some([2; 16]), "stale score won");

    score_run(s, run_at(ws, &format!("run-3-{ws}"), 3_000), [3; 16], 300).await;
    assert_eq!(winner(s, ws).await, Some([3; 16]), "newer observation lost");

    // Equal `obs_observed_at`: `scored_at` decides before `run_id` does.
    score_run(s, run_at(ws, &format!("run-z-{ws}"), 4_000), [4; 16], 400).await;
    score_run(s, run_at(ws, &format!("run-a-{ws}"), 5_000), [5; 16], 400).await;
    assert_eq!(winner(s, ws).await, Some([5; 16]), "run_id beat scored_at");
}

/// One run's version of the contract's observation, state, decision and prediction keys, all
/// at the same `observed_at`/`recorded_at` as the other run's; `v` tells the versions apart.
fn tied_versions(v: f64) -> Owned {
    let mut state = one_state();
    state.value = vec![v];
    let mut decisions = one_decision();
    decisions.taken = vec![v];
    let mut prediction = one_prediction();
    prediction.q = vec![v];
    Owned {
        obs: one_obs(v, 100),
        state,
        decisions,
        predictions: vec![prediction],
        ..Owned::default()
    }
}

/// Every newest-version rule (observations, state, predictions; the decision versions' order)
/// breaks an `observed_at`/`available_at`/`recorded_at` tie on the run's stamped `written_at`,
/// which increases strictly per world, before `run_id`. Here the later stamp has
/// the smaller `run_id`.
pub async fn contract_newest_version_ties_break_on_written_at(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let s = &*store;
    for (run_id, at, v) in [("run-z", 1_000, 15.0), ("run-a", 2_000, 30.0)] {
        let run = run_at(ws, &format!("{run_id}-{ws}"), at);
        append(s, &run, &tied_versions(v)).await;
        commit(s, &run, at).await;
    }
    let prior = s.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(prior.observations.lo, vec![30.0], "observation");
    assert_eq!(prior.state.value, vec![30.0], "state");
    let q: Vec<f64> = prior.predictions.iter().flat_map(|p| p.q.clone()).collect();
    assert_eq!(q, vec![30.0], "prediction");
    assert_eq!(
        prior.decisions.taken,
        vec![15.0, 30.0],
        "decision versions, oldest first"
    );
    let by_id = s.predictions_by_id(ws, WORLD, &[PRED]).await.unwrap();
    let q: Vec<f64> = by_id.iter().flat_map(|p| p.q.clone()).collect();
    assert_eq!(q, vec![30.0], "prediction by id");
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = s
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(
        by_key.taken,
        vec![15.0, 30.0],
        "decisions by key, oldest first"
    );
}

/// Committing a run twice adds no second marker: its rows are seen once by every reader.
pub async fn contract_commit_is_idempotent(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let run = run_ref(ws, &format!("run-c-{ws}"), RunKind::Ingest);
    let owned = Owned {
        decisions: one_decision(),
        ..Owned::default()
    };
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 1_000).await;
    commit(&*store, &run, 2_000).await;
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(by_key.len(), 1, "decisions_by_key after a second commit");
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(
        prior.decisions.len(),
        1,
        "committed().decisions after a second commit"
    );
}

/// A second append under a run id that already appended is ignored: committing the run
/// makes each of its rows visible once.
pub async fn contract_append_is_idempotent_per_run(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let run = run_ref(ws, &format!("run-a2-{ws}"), RunKind::Ingest);
    let owned = Owned {
        decisions: one_decision(),
        ..Owned::default()
    };
    append(&*store, &run, &owned).await;
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 1_000).await;
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(by_key.len(), 1, "decisions_by_key after a second append");
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(
        prior.decisions.len(),
        1,
        "committed().decisions after a second append"
    );
}
