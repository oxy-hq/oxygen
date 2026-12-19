//! Value-fidelity contracts: what is written is what is read, float for float (by `to_bits`) and
//! microsecond for microsecond, with every column of every batch type set and every `Option`
//! both `Some` and `None`.
//!
//! Some columns have no read through [`AirhouseStore`], so no adapter can be asked to return
//! them: a score's metrics (`residual`, `z`, `log_score`, `zero_mass`, `pit_u`, `point`,
//! `value_weight`, `y_ref`, `kind`, coverage), the `score_levels` rows and the `checks`
//! findings. The contract writes them, so a store that refuses a shape fails here, and reads
//! back what the port exposes: a score's `obs_version` and `pred_recorded_at` through
//! `committed().scored`.

use super::fixtures::{Owned, WORLD, append, commit, run_ref, scope_all, series, stamp};
use super::rows::{
    ScoreSpec, TIMES, decision_keys, decision_rows, every_batch_rows, id_of, obs_rows, opt_bits,
    pred_rows, producer, push_score, state_rows, support_bins,
};
use super::store::StoreProbe;
use crate::batch::{
    FeatureId, ObservationBatch, PredictionBatch, ScoreBatch, SeriesKey, StateBatch, TargetId,
};
use crate::ports::store::{AirhouseStore, RunKind, ScoredVersion, StateQuery};
use oxy_airdynamic_wire::codes::{CensorKind, WorldKind};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// A store the contract can drive end to end: the port plus the support task's write.
pub trait StoreUnderTest: AirhouseStore + StoreProbe {}
impl<T: AirhouseStore + StoreProbe + ?Sized> StoreUnderTest for T {}

/// Floats whose bit patterns a lossy path (text, a narrower type, a canonicalising NaN or
/// negative-zero fold) would change.
const VALUES: [f64; 7] = [
    -0.0,
    f64::MIN_POSITIVE / 4.0,
    f64::MAX,
    -f64::MAX,
    0.1 + 0.2,
    1e-310,
    123456.789,
];

/// `values_round_trip_bit_exact`: each of [`VALUES`] is written as an observation bound, a
/// state value, a prediction quantile and point, and a score's times, with [`TIMES`] as the
/// microsecond columns, and every read returns the same bits and the same times.
pub async fn contract_values_round_trip_bit_exact(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let (mut obs, mut state, mut pred) = Default::default();
    let mut scores = ScoreBatch::empty(stamp());
    let want = write_values(&mut obs, &mut state, &mut pred, &mut scores);
    let run = run_ref(ws, &format!("run-values-{ws}"), RunKind::Score);
    let owned = Owned {
        obs,
        state,
        predictions: vec![pred],
        scores: Some(scores),
        ..Owned::default()
    };
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 10).await;

    let prior = store.committed(&scope_all(ws)).await.unwrap();
    let got_obs: Vec<(u64, u64, i64)> = (0..prior.observations.len())
        .map(|i| {
            let o = &prior.observations;
            (o.lo[i].to_bits(), o.hi[i].to_bits(), o.observed_at[i])
        })
        .collect();
    assert_eq!(sorted_by_t(&prior.observations.t, got_obs), want.obs);
    let got_state: Vec<(u64, i64)> = (0..prior.state.len())
        .map(|i| (prior.state.value[i].to_bits(), prior.state.available_at[i]))
        .collect();
    assert_eq!(sorted_by_t(&prior.state.t, got_state), want.state);
    for (i, w) in want.scored.iter().enumerate() {
        assert_eq!(prior.scored.get(&id_of(i)), Some(w), "score {i}");
    }
    assert_eq!(prior.scored.len(), VALUES.len());

    let ids: Vec<_> = (0..VALUES.len()).map(id_of).collect();
    let by_id = store.predictions_by_id(ws, WORLD, &ids).await.unwrap();
    let mut got: BTreeMap<i64, (u64, Option<u64>, i64, i64)> = BTreeMap::new();
    for b in &by_id {
        for i in 0..b.len() {
            let row = (
                b.q[i].to_bits(),
                opt_bits(b.point[i]),
                b.issued_at[i],
                b.recorded_at[i],
            );
            assert!(
                got.insert(b.t[i], row).is_none(),
                "a prediction came back twice"
            );
        }
    }
    assert_eq!(got, want.pred);
}

/// What `write_values` expects back, each keyed by `t` (the value's index).
struct WantValues {
    obs: BTreeMap<i64, (u64, u64, i64)>,
    state: BTreeMap<i64, (u64, i64)>,
    pred: BTreeMap<i64, (u64, Option<u64>, i64, i64)>,
    scored: Vec<ScoredVersion>,
}

fn sorted_by_t<V>(t: &[i64], rows: Vec<V>) -> BTreeMap<i64, V> {
    t.iter().copied().zip(rows).collect()
}

fn write_values(
    obs: &mut ObservationBatch,
    state: &mut StateBatch,
    pred: &mut PredictionBatch,
    scores: &mut ScoreBatch,
) -> WantValues {
    let mut want = WantValues {
        obs: BTreeMap::new(),
        state: BTreeMap::new(),
        pred: BTreeMap::new(),
        scored: Vec::new(),
    };
    pred.levels = vec![0.5];
    for (i, &v) in VALUES.iter().enumerate() {
        let (t, at) = (i as i64, TIMES[i % TIMES.len()]);
        obs.series.push(series());
        obs.target.push(TargetId::from("units"));
        obs.t.push(t);
        obs.lo.push(v);
        obs.hi.push(v);
        obs.kind.push(CensorKind::Exact);
        obs.obs_version.push([i as u8; 16]);
        obs.observed_at.push(at);
        want.obs.insert(t, (v.to_bits(), v.to_bits(), at));
        state.series.push(series());
        state.t.push(t);
        state.feature.push(FeatureId::from("on_hand"));
        state.value.push(v);
        state.available_at.push(at);
        want.state.insert(t, (v.to_bits(), at));
        push_value_prediction(pred, i, v, at);
        want.pred
            .insert(t, (v.to_bits(), Some(v.to_bits()), at, at));
        let spec = ScoreSpec {
            t,
            obs_version: [i as u8; 16],
            obs_observed_at: at,
            pred_recorded_at: at,
            kind: CensorKind::Exact,
            dist: None,
        };
        push_score(scores, id_of(i), &spec);
        want.scored.push(ScoredVersion {
            obs_version: spec.obs_version,
            pred_recorded_at: at,
        });
    }
    want
}

fn push_value_prediction(p: &mut PredictionBatch, i: usize, v: f64, at: i64) {
    p.id.push(id_of(i));
    p.series.push(series());
    p.target.push(TargetId::from("units"));
    p.t.push(i as i64);
    p.issued_at.push(at);
    p.recorded_at.push(at);
    p.horizon.push(1);
    p.producer.push(producer("pusher"));
    p.q.push(v);
    p.point.push(Some(v));
    p.epistemic_sd.push(None);
    p.prob.push(None);
    p.backfill.push(false);
    p.support_violation.push(0);
}

/// One row of each batch type with every column set, `Option`s both `Some` and `None`, written
/// by one run, committed and read back through `committed`, `predictions_by_id`,
/// `decisions_by_key` and `support`, field for field. See the module doc for what no read
/// returns.
pub async fn contract_every_batch_round_trips(store: Arc<dyn StoreUnderTest>, ws: Uuid) {
    let owned = every_batch_rows();
    let run = run_ref(ws, &format!("run-every-{ws}"), RunKind::Score);
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 10).await;

    let prior = store.committed(&scope_all(ws)).await.unwrap();
    assert_eq!(obs_rows(&prior.observations), obs_rows(&owned.obs));
    assert_eq!(state_rows(&prior.state), state_rows(&owned.state));
    let scored = owned.scores.as_ref().unwrap();
    for i in 0..scored.len() {
        let want = ScoredVersion {
            obs_version: scored.obs_version[i],
            pred_recorded_at: scored.pred_recorded_at[i],
        };
        assert_eq!(
            prior.scored.get(&scored.prediction[i]),
            Some(&want),
            "score {i}"
        );
    }
    assert_eq!(prior.scored.len(), scored.len());

    let ids: Vec<_> = (0..4).map(id_of).collect();
    let by_id = store.predictions_by_id(ws, WORLD, &ids).await.unwrap();
    assert_eq!(pred_rows(&by_id), pred_rows(&owned.predictions));
    assert_eq!(pred_rows(&prior.predictions), pred_rows(&owned.predictions));
    assert_eq!(by_id.len(), 2, "one batch per level grid");

    let keys = decision_keys(&owned.decisions);
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &keys)
        .await
        .unwrap();
    assert_eq!(decision_rows(&by_key), decision_rows(&owned.decisions));
    assert_eq!(
        decision_rows(&prior.decisions),
        decision_rows(&owned.decisions)
    );

    let q = StateQuery {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        series: vec![
            SeriesKey::new(WORLD, "units", "A"),
            SeriesKey::new(WORLD, "units", "B"),
        ],
        features: vec![FeatureId::from("on_hand"), FeatureId::from("price")],
        as_of_us: vec![TIMES[3], TIMES[3]],
    };
    let at = store.state_at(&q).await.unwrap();
    assert_eq!(
        state_rows(&at),
        state_rows(&owned.state),
        "both features, as of an instant after both"
    );

    check_support(&*store, ws).await;
}

/// Support bins with and without pairs, written through the probe and read back by `support`
/// and `committed`. A float is non-zero, finite and not NaN, so `==` is bit equality here.
async fn check_support(store: &dyn StoreUnderTest, ws: Uuid) {
    let want = [support_bins("pusher", true), support_bins("vendor", false)];
    for b in &want {
        store.put_support(ws, WORLD, b.clone()).await;
    }
    let producers = [Arc::from("pusher"), Arc::from("vendor")];
    let mut got = store.support(ws, WORLD, &producers).await.unwrap();
    got.sort_by(|a, b| a.producer.cmp(&b.producer));
    assert_eq!(got, want);
    let prior = store.committed(&scope_all(ws)).await.unwrap();
    let mut all = prior.support;
    all.sort_by(|a, b| a.producer.cmp(&b.producer));
    assert_eq!(all, want);
}
