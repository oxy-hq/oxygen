//! The reads the engine relies on beyond visibility and dedupe: `state_at` as of an instant,
//! `entity_first_t`, the `scored` range, warehouse predictions outside the window, `world_kind`
//! isolation and the support bins.

use super::{
    Owned, PRED, WORLD, append, commit, one_prediction, one_score, run_at, scope, series, stamp,
};
use oxy_airdynamic::batch::{FeatureId, ObservationBatch, SeriesKey, StateBatch, TargetId};
use oxy_airdynamic::ports::store::{
    AirhouseStore, ReadScope, RunRef, ScoredVersion, StateQuery, SupportBins,
};
use oxy_airdynamic::support::{SupportParams, SupportSummary};
use oxy_airdynamic_wire::codes::{CensorKind, PredictionSource, WorldKind};
use std::collections::BTreeSet;
use std::sync::Arc;
use uuid::Uuid;

/// What a store backend exposes to the contract beyond [`AirhouseStore`]: the support task's
/// write, which no engine port makes.
#[async_trait::async_trait]
pub(crate) trait StoreProbe: Send + Sync {
    /// Writes `bins` as the support task does, fitted and written after every earlier put.
    async fn put_support(&self, ws: Uuid, world: &str, bins: SupportBins);
}

fn state_rows(rows: &[(&SeriesKey, i64, &str, f64, i64)]) -> StateBatch {
    let mut s = StateBatch::default();
    for &(series, t, f, v, at) in rows {
        s.series.push(series.clone());
        s.t.push(t);
        s.feature.push(FeatureId::from(f));
        s.value.push(v);
        s.available_at.push(at);
    }
    s
}

/// Appends `owned` as run `name` written at `at`, and commits it.
async fn landed(store: &dyn AirhouseStore, run: RunRef, owned: Owned) {
    append(store, &run, &owned).await;
    commit(store, &run, run.written_at_us).await;
}

/// `state_at` filters on the stored `available_at` first, then takes the latest `t` per
/// feature: a later step that became available earlier beats an earlier step that became
/// available later. A feature with nothing available is absent, and only the listed features
/// are read.
pub(crate) async fn contract_state_at_reads_as_of(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let (a, b) = (series(), SeriesKey::new(WORLD, "units", "B"));
    let owned = Owned {
        state: state_rows(&[
            (&a, 1, "stock", 1.0, 100),
            (&a, 2, "stock", 2.0, 300),
            (&a, 3, "stock", 3.0, 200),
            (&a, 3, "price", 9.0, 50),
            (&b, 1, "stock", 7.0, 100),
        ]),
        ..Owned::default()
    };
    landed(&*store, run_at(ws, &format!("run-sa-{ws}"), 10), owned).await;
    let read = |series: Vec<SeriesKey>, as_of_us: Vec<i64>| StateQuery {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        series,
        features: vec![FeatureId::from("stock")],
        as_of_us,
    };
    let q = read(
        vec![a.clone(), a.clone(), a.clone(), a, b.clone(), b],
        vec![50, 150, 250, 350, 99, 100],
    );
    let got = store.state_at(&q).await.unwrap();
    let rows: BTreeSet<(String, i64, String, u64)> = (0..got.len())
        .map(|i| {
            let s = got.series[i].0.to_string();
            (
                s,
                got.t[i],
                got.feature[i].0.to_string(),
                got.value[i].to_bits(),
            )
        })
        .collect();
    let want: BTreeSet<_> = [
        ("A", 1, 1.0), // as of 150
        ("A", 3, 3.0), // as of 250 and 350: t = 3 landed at 200, t = 2 at 300
        ("B", 1, 7.0), // as of 100; as of 99 nothing is available
    ]
    .into_iter()
    .map(|(e, t, v)| {
        (
            format!("{WORLD}|units|{e}"),
            t,
            "stock".to_string(),
            f64::to_bits(v),
        )
    })
    .collect();
    assert_eq!(
        rows, want,
        "price is not listed; as of 50 nothing is available"
    );
}

fn obs_at(entity: &str, t: i64) -> ObservationBatch {
    ObservationBatch {
        series: vec![SeriesKey::new(WORLD, "units", entity)],
        target: vec![TargetId::from("units")],
        t: vec![t],
        lo: vec![1.0],
        hi: vec![1.0],
        kind: vec![CensorKind::Exact],
        obs_version: vec![[1; 16]],
        observed_at: vec![t],
    }
}

/// `entity_first_t` answers, per series with a committed observation, a `t` the engine can
/// compare with the window's `from`: the exact first `t` when it is at or after `from`, and any
/// `t` before `from` when the series has one there (an adapter may stop at the first such row).
/// A series with no committed observation is absent.
pub(crate) async fn contract_entity_first_t(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    for (n, (entity, t)) in [("A", 3), ("A", 12), ("B", 11), ("B", 14)]
        .iter()
        .enumerate()
    {
        let owned = Owned {
            obs: obs_at(entity, *t),
            ..Owned::default()
        };
        landed(
            &*store,
            run_at(ws, &format!("run-ef{n}-{ws}"), 10 + n as i64),
            owned,
        )
        .await;
    }
    let prior = store.committed(&scope(ws, 10, 20)).await.unwrap();
    let first = |e: &str| {
        let key = (TargetId::from("units"), SeriesKey::new(WORLD, "units", e));
        prior.entity_first_t.get(&key).copied()
    };
    assert!(
        first("A").is_some_and(|t| t < 10),
        "A was seen before the window"
    );
    assert_eq!(first("B"), Some(11), "B is new: its exact first t");
    assert_eq!(first("C"), None, "never observed");
}

/// One score row of `id` at step `t`, of `kind`, scored against `obs` (observed at `obs_at`)
/// and prediction version `pred_at`.
fn score_of(id: [u8; 16], t: i64, kind: CensorKind, obs: (u8, i64), pred_at: i64) -> Owned {
    let mut s = one_score([obs.0; 16], obs.1);
    s.prediction[0] = id;
    s.t[0] = t;
    s.kind[0] = kind;
    s.pred_recorded_at[0] = pred_at;
    Owned {
        scores: Some(s),
        ..Owned::default()
    }
}

/// `committed().scored` reads score rows with `t ∈ [obs_from, to]`, references included (a
/// reference's id is a score row like any other's), each id's winner by the score dedupe with
/// its `obs_version` and `pred_recorded_at`; a winner of kind `closed` (a retraction) stays in
/// it, since the engine must know the id was scored to re-score it on a restore.
pub(crate) async fn contract_scored_range_and_retractions(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let (reference, early, retracted, late) = ([8; 16], [9; 16], [10; 16], [11; 16]);
    let rows = [
        (PRED, 10, CensorKind::Exact, (2, 100), 6),
        (reference, 8, CensorKind::Exact, (3, 100), 8),
        (early, 7, CensorKind::Exact, (4, 100), 7),
        (retracted, 10, CensorKind::Exact, (5, 100), 6),
        (late, 21, CensorKind::Exact, (6, 100), 6),
    ];
    for (n, (id, t, kind, obs, pred_at)) in rows.into_iter().enumerate() {
        let run = run_at(ws, &format!("run-sc{n}-{ws}"), 10 + n as i64);
        landed(&*store, run, score_of(id, t, kind, obs, pred_at)).await;
    }
    // The retraction carries the key's current observation, so it wins on `obs_observed_at`.
    let retraction = score_of(retracted, 10, CensorKind::Closed, (12, 200), 6);
    landed(
        &*store,
        run_at(ws, &format!("run-scr-{ws}"), 50),
        retraction,
    )
    .await;
    let scope = ReadScope {
        obs_from: 8,
        ..scope(ws, 9, 20)
    };
    let prior = store.committed(&scope).await.unwrap();
    let v = |obs: u8, pred_recorded_at| ScoredVersion {
        obs_version: [obs; 16],
        pred_recorded_at,
    };
    let want = [(PRED, v(2, 6)), (reference, v(3, 8)), (retracted, v(12, 6))];
    assert_eq!(
        prior.scored,
        want.into_iter().collect(),
        "t = 7 and t = 21 are outside"
    );
}

/// `committed().predictions` adds a warehouse producer's prediction issued in the warehouse
/// issue range whatever its `t`; a push source's prediction outside the window is not read,
/// nor a warehouse one issued outside the range.
pub(crate) async fn contract_warehouse_predictions_outside_window(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let cases = [
        ([21; 16], PredictionSource::Warehouse, 500, true),
        ([22; 16], PredictionSource::HostOp, 500, false),
        ([23; 16], PredictionSource::Warehouse, 50, false),
    ];
    for (n, (id, source, issued_at, _)) in cases.iter().enumerate() {
        let mut p = one_prediction();
        p.id[0] = *id;
        p.t[0] = 30;
        p.issued_at[0] = *issued_at;
        let owned = Owned {
            predictions: vec![p],
            ..Owned::default()
        };
        let run = RunRef {
            source: *source,
            ..run_at(ws, &format!("run-wp{n}-{ws}"), 10 + n as i64)
        };
        landed(&*store, run, owned).await;
    }
    let scope = ReadScope {
        warehouse_issued_from_us: 100,
        warehouse_issued_to_us: 1_000,
        ..scope(ws, 0, 20)
    };
    let prior = store.committed(&scope).await.unwrap();
    let got: BTreeSet<[u8; 16]> = prior
        .predictions
        .iter()
        .flat_map(|b| b.id.clone())
        .collect();
    let want: BTreeSet<[u8; 16]> = cases.iter().filter(|c| c.3).map(|c| c.0).collect();
    assert_eq!(got, want);
}

/// A `sim` run's rows are invisible to a `real` read, and the other way round: `world_kind`
/// is part of every logical key (design §10.2).
pub(crate) async fn contract_world_kind_isolation(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let mut sim_stamp = stamp();
    sim_stamp.world_kind = WorldKind::Sim;
    let sim = RunRef {
        stamp: sim_stamp,
        ..run_at(ws, &format!("run-sim-{ws}"), 10)
    };
    let owned = Owned {
        obs: obs_at("A", 10),
        state: state_rows(&[(&series(), 10, "stock", 1.0, 5)]),
        decisions: super::one_decision(),
        predictions: vec![one_prediction()],
        scores: Some(one_score([2; 16], 100)),
        ..Owned::default()
    };
    landed(&*store, sim, owned).await;
    let real = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert!(real.observations.is_empty() && real.state.is_empty());
    assert!(real.decisions.is_empty() && real.scored.is_empty());
    assert!(real.predictions.iter().all(|b| b.is_empty()));
    let sim_scope = ReadScope {
        world_kind: WorldKind::Sim,
        ..scope(ws, 0, 20)
    };
    let seen = store.committed(&sim_scope).await.unwrap();
    assert_eq!(seen.observations.len(), 1, "the sim read sees the sim run");
    assert_eq!(seen.scored.len(), 1);
}

fn bins(producer: &str, version: &str, n_min: u64) -> SupportBins {
    SupportBins {
        producer: Arc::from(producer),
        model_version: Arc::from(version),
        features: vec![],
        params: SupportParams {
            bins: 20,
            tail: 0.005,
            n_min,
        },
        summary: SupportSummary {
            feature: vec![],
            bin_lo: vec![],
            bin_hi: vec![],
            count: vec![],
            range_lo: vec![],
            range_hi: vec![],
        },
        pairs: vec![],
        pair_summary: None,
    }
}

/// `support` returns the newest bins of each (producer, model version) of the listed
/// producers (by `fitted_at`, then `written_at`, then `run_id`): a newer fit of one version
/// replaces it, and another version of the producer is kept beside it. `committed().support`
/// is the same for every producer.
pub(crate) async fn contract_support_newest_per_model_version(
    store: Arc<dyn AirhouseStore>,
    probe: &dyn StoreProbe,
    ws: Uuid,
) {
    for b in [
        bins("pusher", "v1", 10),
        bins("pusher", "v2", 30),
        bins("vendor", "v1", 40),
        bins("pusher", "v1", 20),
    ] {
        probe.put_support(ws, WORLD, b).await;
    }
    let got = store
        .support(ws, WORLD, &[Arc::from("pusher")])
        .await
        .unwrap();
    let mut seen: Vec<(String, String, u64)> = got
        .iter()
        .map(|b| {
            (
                b.producer.to_string(),
                b.model_version.to_string(),
                b.params.n_min,
            )
        })
        .collect();
    seen.sort();
    let want = |p: &str, v: &str, n| (p.to_string(), v.to_string(), n);
    assert_eq!(
        seen,
        vec![want("pusher", "v1", 20), want("pusher", "v2", 30)]
    );
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(
        prior.support.len(),
        3,
        "every producer's newest per version"
    );
}
