//! What the engine's contract does not pin but the reads must hold: a re-appended run's
//! quantiles come back once, state picks a key's newest version before filtering on
//! `available_at`, a grid out of order or support out of shape is refused, and support bins
//! round-trip at their edges (no bins, pairs without a pair summary, a summary with no bins).

use crate::duckdb_airhouse::DuckDbAirhouse;
use crate::probed::Probed;
use oxy_airdynamic::batch::{
    FeatureId, ModelRef, PredictionBatch, SeriesKey, StateBatch, TargetId,
};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, RunKind, RunRef, StateQuery, SupportBins,
};
use oxy_airdynamic::support::{PairSummary, SupportParams, SupportSummary};
use oxy_airdynamic::testkit::{self, StoreProbe, WORLD, run_ref};
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_api_airdynamic::LiveAirhouseStore;
use std::sync::Arc;
use uuid::Uuid;

use super::Batches;

fn series() -> SeriesKey {
    SeriesKey::new(WORLD, "units", "A")
}

fn grid(levels: Vec<f64>) -> PredictionBatch {
    let k = levels.len();
    PredictionBatch {
        id: vec![[4; 16]],
        series: vec![series()],
        target: vec![TargetId::from("units")],
        t: vec![10],
        issued_at: vec![5],
        recorded_at: vec![6],
        horizon: vec![1],
        producer: vec![ModelRef {
            model_id: Uuid::from_u128(9),
            family: Arc::from("pusher"),
            version: Arc::from("v1"),
            config_hash: Arc::from(""),
        }],
        q: (0..k).map(|i| i as f64 + 0.5).collect(),
        levels,
        point: vec![None],
        epistemic_sd: vec![None],
        prob: vec![None],
        backfill: vec![false],
        support_violation: vec![0],
    }
}

async fn land(store: &LiveAirhouseStore, run: &RunRef, b: &Batches) {
    store.append(run, &b.rows()).await.expect("append");
    let info = CommitInfo {
        watermark: None,
        committed_at_us: run.written_at_us,
    };
    store.commit(run, &info).await.expect("commit");
}

fn duck() -> LiveAirhouseStore {
    LiveAirhouseStore::new(Arc::new(DuckDbAirhouse::new()))
}

#[tokio::test]
async fn a_reappended_grid_reads_back_once() {
    let store = duck();
    let run = run_ref(testkit::WS, "run-q", RunKind::Ingest);
    let mut b = Batches::new();
    b.predictions = vec![grid(vec![0.1, 0.5, 0.9])];
    store.append(&run, &b.rows()).await.expect("first append");
    land(&store, &run, &b).await;
    let got = store
        .predictions_by_id(testkit::WS, WORLD, &[[4; 16]])
        .await
        .expect("read");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].levels, vec![0.1, 0.5, 0.9]);
    assert_eq!(got[0].q, vec![0.5, 1.5, 2.5]);
}

#[tokio::test]
async fn a_grid_out_of_order_is_refused() {
    let store = duck();
    let run = run_ref(testkit::WS, "run-q", RunKind::Ingest);
    let mut b = Batches::new();
    b.predictions = vec![grid(vec![0.5, 0.1])];
    let err = store.append(&run, &b.rows()).await.expect_err("refused");
    assert!(matches!(err, PortError::Refused(_)), "{err:?}");
}

fn state(value: f64, available_at: i64) -> StateBatch {
    StateBatch {
        series: vec![series()],
        t: vec![3],
        feature: vec![FeatureId::from("stock")],
        value: vec![value],
        available_at: vec![available_at],
    }
}

/// A key's newer version became available later than its older one: as of an instant
/// between the two, the key has no value, since the newest version is not yet available and
/// an older one is never read in its place.
#[tokio::test]
async fn state_picks_the_newest_version_before_filtering_on_available_at() {
    let store = duck();
    for (n, (v, at)) in [(1.0, 100), (2.0, 300)].into_iter().enumerate() {
        let run = RunRef {
            written_at_us: 10 + n as i64,
            grain: None,
            ..run_ref(testkit::WS, &format!("run-s{n}"), RunKind::Ingest)
        };
        let mut b = Batches::new();
        b.state = state(v, at);
        land(&store, &run, &b).await;
    }
    let q = |as_of: i64| StateQuery {
        workspace_id: testkit::WS,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        series: vec![series()],
        features: vec![FeatureId::from("stock")],
        as_of_us: vec![as_of],
    };
    assert!(store.state_at(&q(200)).await.expect("read").is_empty());
    assert_eq!(
        store.state_at(&q(300)).await.expect("read").value,
        vec![2.0]
    );
}

fn bins(features: usize, bins: usize, pairs: usize, summary: Option<usize>) -> SupportBins {
    let f = |n: usize| FeatureId::from(format!("f{n}").as_str());
    SupportBins {
        producer: Arc::from("p"),
        model_version: Arc::from("v1"),
        features: (0..features).map(f).collect(),
        params: SupportParams {
            bins: 7,
            tail: 0.01,
            n_min: 3,
        },
        summary: SupportSummary {
            feature: (0..bins).map(|i| (i % features.max(1)) as u16).collect(),
            bin_lo: (0..bins).map(|i| i as f64).collect(),
            bin_hi: (0..bins).map(|i| i as f64 + 0.5).collect(),
            count: (0..bins).map(|i| i as u64 + 1).collect(),
            range_lo: (0..features).map(|i| -(i as f64)).collect(),
            range_hi: (0..features).map(|i| i as f64 + 9.0).collect(),
        },
        pairs: (0..pairs).map(|j| (f(j + 10), f(j + 20))).collect(),
        pair_summary: summary.map(|n| PairSummary {
            pair: (0..n).map(|i| (i % pairs.max(1)) as u16).collect(),
            bin_lo: (0..n).map(|i| i as f64).collect(),
            bin_hi: (0..n).map(|i| i as f64 + 1.0).collect(),
            seen_lo: (0..n).map(|i| i as f64 - 1.0).collect(),
            seen_hi: (0..n).map(|i| i as f64 + 2.0).collect(),
        }),
    }
}

/// Each shape reads back as written: nothing fitted, features with no bins, bins of features
/// interleaved, pairs without a pair summary, and a pair summary with no bins.
#[tokio::test]
async fn support_round_trips_at_its_edges() {
    let shapes = [
        bins(0, 0, 0, None),
        bins(2, 0, 0, None),
        bins(2, 5, 0, None),
        bins(1, 2, 2, None),
        bins(1, 2, 2, Some(0)),
        bins(1, 2, 2, Some(3)),
    ];
    for want in shapes {
        let probed = Probed::new(Arc::new(DuckDbAirhouse::new()), 1);
        probed.put_support(testkit::WS, WORLD, want.clone()).await;
        let got = probed
            .support(testkit::WS, WORLD, &[Arc::from("p")])
            .await
            .expect("read");
        assert_eq!(got, vec![want]);
    }
}

#[tokio::test]
async fn support_out_of_shape_is_refused() {
    let store = duck();
    let run = run_ref(testkit::WS, "run-sup", RunKind::Ingest);
    let mut bad = bins(1, 2, 0, None);
    bad.summary.feature[1] = 4;
    let mut short = bins(2, 2, 0, None);
    short.summary.range_hi.pop();
    let mut inf = bins(1, 1, 0, None);
    inf.summary.bin_hi[0] = f64::INFINITY;
    for b in [bad, short, inf] {
        let err = store.append_support(&run, &b).await.expect_err("refused");
        assert!(matches!(err, PortError::Refused(_)), "{err:?}");
    }
}

/// Reads of an untouched workspace see empty tables, not a missing-table error.
#[tokio::test]
async fn reads_of_an_empty_world_are_empty() {
    let store = duck();
    let prior = store
        .committed(&testkit::scope_all(testkit::WS))
        .await
        .expect("committed");
    assert!(prior.observations.is_empty() && prior.predictions.is_empty());
    assert!(prior.state.is_empty() && prior.support.is_empty());
}
