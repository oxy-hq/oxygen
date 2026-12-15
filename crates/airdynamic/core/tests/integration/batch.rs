use oxy_airdynamic::batch::{
    DetectionBatch, DetectorKey, DetectorMode, ModelRef, PredictionBatch, RunStamp, ScoreBatch,
    SeriesKey, TargetId,
};
use oxy_airdynamic::cusum::{CusumState, Hit};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::lag1::{Lag1State, Lag1Test};
use oxy_airdynamic::score::CoverageOut;
use oxy_airdynamic_wire::codes::CoverState;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_airdynamic_wire::codes::{Dir, HitKind};
use std::sync::Arc;

fn mref() -> ModelRef {
    ModelRef {
        model_id: uuid::Uuid::nil(),
        family: "f".into(),
        version: "1".into(),
        config_hash: "h".into(),
    }
}

fn pred(n: usize) -> PredictionBatch {
    PredictionBatch {
        id: vec![[0; 16]; n],
        series: vec![SeriesKey("w|t|e".into()); n],
        t: vec![0; n],
        issued_at: vec![0; n],
        horizon: vec![1; n],
        producer: vec![mref(); n],
        levels: vec![0.1, 0.9],
        q: vec![0.0; 2 * n],
        point: vec![None; n],
        epistemic_sd: vec![None; n],
        prob: vec![None; n],
        backfill: vec![false; n],
        support_violation: vec![0; n],
    }
}

#[test]
fn batch_shape_mismatch_is_refused() {
    let mut b = pred(3);
    assert_eq!(b.len(), 3);
    b.check_shape().unwrap();
    b.t.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = pred(3);
    b.q.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = pred(2);
    b.levels.clear();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // levels empty but prob unset: refused
    b.q.clear();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // occurrence layout: prob set on every row
    b.prob = vec![Some(0.3); 2];
    b.check_shape().unwrap();
    // levels present with a prob set: refused
    let mut c = pred(2);
    c.prob[0] = Some(0.5);
    assert!(matches!(c.check_shape(), Err(KernelError::Shape { .. })));
}

/// R20: with no levels a row is occurrence (prob) or point-only (point), exactly one.
#[test]
fn point_only_rows_are_representable() {
    let mut b = pred(3);
    b.levels.clear();
    b.q.clear();
    b.prob = vec![Some(0.3), None, None];
    b.point = vec![None, Some(4.0), Some(5.0)];
    b.check_shape().unwrap();
    // both set on a row: refused
    b.point[0] = Some(1.0);
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // neither set: refused
    b.point[0] = None;
    b.prob[0] = None;
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // a point alongside quantiles stays fine
    let mut q = pred(1);
    q.point[0] = Some(2.0);
    q.check_shape().unwrap();
}

fn score(n: usize, l: usize) -> ScoreBatch {
    ScoreBatch {
        prediction: vec![[0; 16]; n],
        obs_version: vec![[0; 16]; n],
        obs_observed_at: vec![0; n],
        series: vec![SeriesKey("s".into()); n],
        group: vec![Some(Arc::from("g")); n],
        target: vec!["y".into(); n],
        producer: vec![mref(); n],
        horizon: vec![1; n],
        issued_at: vec![0; n],
        backfill: vec![false; n],
        settled: vec![true; n],
        t: vec![0; n],
        residual: vec![0.0; n],
        has_dist: vec![true; n],
        z: vec![Some(0.0); n],
        informative: vec![true; n],
        log_score: vec![Some(0.0); n],
        cover: CoverageOut {
            credit: vec![0.0; n * l],
            state: vec![CoverState::In; n * l],
        },
        support_violation: vec![0; n],
        stamp: RunStamp {
            revision: "r".into(),
            module_build: "b".into(),
            kernel: "k",
            world_kind: WorldKind::Real,
        },
    }
}

#[test]
fn score_shape_is_checked() {
    let b = score(4, 3);
    assert_eq!(b.len(), 4);
    b.check_shape().unwrap();
    let mut b = score(4, 3);
    b.z.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = score(4, 3);
    b.cover.credit.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = score(4, 3);
    b.cover.state.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = score(4, 3);
    b.has_dist.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // a point-only row has no z and no log score
    let mut b = score(4, 3);
    b.has_dist[2] = false;
    assert!(matches!(
        b.check_shape(),
        Err(KernelError::InvalidRow { row: 2, .. })
    ));
    b.z[2] = None;
    b.log_score[2] = None;
    b.check_shape().unwrap();
}

#[test]
fn detection_batch_counts_every_list_and_checks_hit_keys() {
    let key = DetectorKey {
        world_kind: WorldKind::Real,
        series: SeriesKey("s".into()),
        target: TargetId::from("y"),
        producer_family: "f".into(),
        horizon: 1,
        mode: DetectorMode::Live,
    };
    let hit = |key_idx| Hit {
        key_idx,
        t: 1,
        dir: Dir::Up,
        kind: HitKind::Open,
        stat: 5.0,
    };
    let mut b = DetectionBatch {
        hits: vec![hit(0)],
        cusum: vec![(key.clone(), CusumState::default())],
        lag1: vec![(
            key,
            Lag1State::default(),
            Lag1Test {
                rho: 0.0,
                stat: 0.0,
                p: 1.0,
            },
        )],
        watermark: 0,
    };
    assert_eq!(b.len(), 3);
    b.check_shape().unwrap();
    b.hits.push(hit(1));
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let only_state = DetectionBatch {
        hits: vec![],
        lag1: vec![],
        ..b
    };
    assert!(!only_state.is_empty());
}
