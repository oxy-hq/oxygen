use oxy_airdynamic::batch::{
    DetectionBatch, DetectorKey, DetectorMode, ModelRef, PredictionBatch, RunStamp, ScoreBatch,
    SeriesKey, TargetId,
};
use oxy_airdynamic::cusum::{CusumState, Hit};
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::lag1::{Lag1State, Lag1Test};
use oxy_airdynamic::rows::{
    CheckSummary, Finding, FindingBatch, ProducerRows, ScoreLevels, summarize,
};
use oxy_airdynamic::score::CoverageOut;
use oxy_airdynamic_wire::codes::WorldKind;
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, CoverState, LevelMetric};
use oxy_airdynamic_wire::codes::{Dir, HitKind};
use proptest::prelude::*;
use std::collections::BTreeMap;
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
        target: vec!["t".into(); n],
        t: vec![0; n],
        issued_at: vec![0; n],
        recorded_at: vec![0; n],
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
        pred_recorded_at: vec![0; n],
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
        zero_mass: vec![false; n],
        pit_u: vec![Some(0.5); n],
        point: vec![0.0; n],
        value_weight: vec![None; n],
        y_ref: vec![0.0; n],
        kind: vec![CensorKind::Exact; n],
        cover: CoverageOut {
            credit: vec![0.0; n * l],
            state: vec![CoverState::In; n * l],
        },
        support_violation: vec![0; n],
        stamp: RunStamp {
            revision: "r".into(),
            module_build: "b".into(),
            kernel: "k".into(),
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
    b.pit_u[2] = None;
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

fn invalid_row(r: Result<(), KernelError>, row: usize) {
    assert!(
        matches!(r, Err(KernelError::InvalidRow { row: got, .. }) if got == row),
        "{r:?}"
    );
}

#[test]
fn score_batch_zero_mass_invariant() {
    let mut b = score(3, 2);
    b.zero_mass[1] = true; // flag with a finite log score
    invalid_row(b.check_shape(), 1);
    let mut b = score(3, 2);
    b.log_score[2] = Some(f64::NEG_INFINITY); // -inf without the flag
    invalid_row(b.check_shape(), 2);
    b.zero_mass[2] = true;
    b.check_shape().unwrap();
    // any other non-finite log score, and a non-finite pit_u, are refused
    let mut b = score(3, 2);
    b.log_score[0] = Some(f64::NAN);
    invalid_row(b.check_shape(), 0);
    let mut b = score(3, 2);
    b.log_score[0] = Some(f64::INFINITY);
    invalid_row(b.check_shape(), 0);
    let mut b = score(3, 2);
    b.pit_u[1] = Some(f64::NAN);
    invalid_row(b.check_shape(), 1);
    // pit_u is None exactly where has_dist is false
    let mut b = score(3, 2);
    b.pit_u[1] = None;
    invalid_row(b.check_shape(), 1);
    let mut b = score(3, 2);
    b.has_dist[0] = false;
    b.z[0] = None;
    b.log_score[0] = None;
    invalid_row(b.check_shape(), 0); // pit_u still set
    let mut b = score(3, 2);
    b.kind.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
}

fn levels() -> ScoreLevels {
    ScoreLevels {
        prediction: vec![[0; 16], [0; 16], [0; 16], [1; 16]],
        obs_observed_at: vec![0; 4],
        metric: vec![
            LevelMetric::Pinball,
            LevelMetric::Pinball,
            LevelMetric::Coverage,
            LevelMetric::Pinball,
        ],
        level: vec![0.1, 0.9, 0.5, 0.1],
        value: vec![1.0; 4],
        state: vec![None, None, Some(CoverState::In), None],
    }
}

#[test]
fn score_levels_sorted() {
    let l = levels();
    assert_eq!(l.len(), 4);
    l.check_shape().unwrap();
    let mut b = levels();
    b.level.swap(0, 1);
    invalid_row(b.check_shape(), 1);
    let mut b = levels();
    b.metric.swap(1, 2); // coverage before pinball
    b.state.swap(1, 2);
    invalid_row(b.check_shape(), 2);
    let mut b = levels();
    b.state[0] = Some(CoverState::Out); // pinball with a state
    invalid_row(b.check_shape(), 0);
    let mut b = levels();
    b.level[1] = 0.1; // one (prediction, metric, level) twice: at most one row per key
    invalid_row(b.check_shape(), 1);
    let mut b = levels();
    b.state[2] = None; // coverage without one
    invalid_row(b.check_shape(), 2);
    let mut b = levels();
    b.value.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
}

fn producer_rows(n: usize) -> ProducerRows {
    ProducerRows {
        producer: "p".into(),
        target: vec!["y".into(); n],
        entity: vec!["e".into(); n],
        t: vec![0; n],
        issued_at: vec![0; n],
        model_version: vec!["1".into(); n],
        config_hash: vec!["h".into(); n],
        levels: vec![0.1, 0.9],
        q: vec![0.0; 2 * n],
        point: vec![None; n],
        prob: vec![None; n],
        epistemic_sd: vec![None; n],
        features: BTreeMap::from([("f".into(), vec![0.0; n])]),
        feature_available_at: BTreeMap::new(),
    }
}

#[test]
fn producer_rows_shape() {
    let b = producer_rows(3);
    assert_eq!(b.len(), 3);
    b.check_shape().unwrap();
    let mut b = producer_rows(3);
    b.entity.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = producer_rows(3);
    b.q.pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = producer_rows(3);
    b.features.get_mut(&"f".into()).unwrap().pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // availability: one entry per row, only for a feature column the rows carry
    let mut b = producer_rows(3);
    b.feature_available_at
        .insert("f".into(), vec![Some(1), None, Some(2)]);
    b.check_shape().unwrap();
    b.feature_available_at.get_mut(&"f".into()).unwrap().pop();
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    let mut b = producer_rows(3);
    b.feature_available_at.insert("g".into(), vec![None; 3]);
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
    // occurrence layout
    let mut b = producer_rows(2);
    b.levels.clear();
    b.q.clear();
    b.prob = vec![Some(0.2), None];
    b.point = vec![None, Some(3.0)];
    b.check_shape().unwrap();
    b.point[0] = Some(1.0);
    assert!(matches!(b.check_shape(), Err(KernelError::Shape { .. })));
}

#[test]
fn series_key_layout() {
    assert_eq!(SeriesKey::new("w", "t", "e").0.as_ref(), "w|t|e");
}

fn finding(check: CheckCode, series: &str, value: Option<f64>) -> Finding {
    Finding {
        check,
        target: Some("y".into()),
        producer: Some("p".into()),
        series: Some(SeriesKey::from(series)),
        t: Some(7),
        count: 1,
        value,
    }
}

#[test]
fn summary_drops_entity_and_value() {
    let mut f = FindingBatch::default();
    f.push(finding(CheckCode::LowCoverage, "s1", Some(0.5)));
    f.push(finding(CheckCode::Leak, "s1", None));
    f.push(finding(CheckCode::Leak, "s2", None));
    f.push(finding(CheckCode::Leak, "s2", Some(9.0)));
    f.check_shape().unwrap();
    assert_eq!(f.len(), 4);
    let s = summarize(&f);
    assert_eq!(
        s,
        CheckSummary {
            check: vec![CheckCode::Leak, CheckCode::LowCoverage],
            target: vec![Some("y".into()); 2],
            producer: vec![Some("p".into()); 2],
            count: vec![3, 1],
        }
    );
    assert!(summarize(&FindingBatch::default()).check.is_empty());
    let mut g = f.clone();
    g.t.pop();
    assert!(matches!(g.check_shape(), Err(KernelError::Shape { .. })));
}

fn finding_for(
    check: CheckCode,
    target: Option<&str>,
    producer: Option<&str>,
    count: u64,
) -> Finding {
    Finding {
        check,
        target: target.map(TargetId::from),
        producer: producer.map(Arc::from),
        series: None,
        t: None,
        count,
        value: None,
    }
}

#[test]
fn summary_keys_on_check_target_and_producer() {
    let mut f = FindingBatch::default();
    // same check, 2 targets x 2 producers, with distinct counts
    f.push(finding_for(CheckCode::Leak, Some("b"), Some("q"), 8));
    f.push(finding_for(CheckCode::Leak, Some("a"), Some("p"), 1));
    f.push(finding_for(CheckCode::Leak, Some("a"), Some("q"), 2));
    f.push(finding_for(CheckCode::Leak, Some("b"), Some("p"), 4));
    f.push(finding_for(CheckCode::Leak, Some("a"), Some("p"), 16));
    let s = summarize(&f);
    assert_eq!(s.count, vec![17, 2, 4, 8]);
    assert_eq!(
        s.target,
        vec![
            Some("a".into()),
            Some("a".into()),
            Some("b".into()),
            Some("b".into())
        ]
    );
    assert_eq!(
        s.producer,
        vec![
            Some("p".into()),
            Some("q".into()),
            Some("p".into()),
            Some("q".into())
        ]
    );
}

#[test]
fn summary_orders_none_before_some() {
    let mut g = FindingBatch::default();
    g.push(finding_for(CheckCode::Leak, Some("a"), Some("p"), 1));
    g.push(finding_for(CheckCode::Leak, None, Some("p"), 2));
    g.push(finding_for(CheckCode::Leak, Some("a"), None, 4));
    g.push(finding_for(CheckCode::Leak, None, None, 8));
    g.push(finding_for(CheckCode::Closed, Some("z"), Some("z"), 16));
    let s = summarize(&g);
    // sorted by check code first (Closed = 1 before Leak = 4), then target, then producer
    assert_eq!(s.count, vec![16, 8, 2, 4, 1]);
    assert_eq!(s.target[1], None);
    assert_eq!(s.producer[1], None);
    assert_eq!(
        (s.target[2].clone(), s.producer[2].clone()),
        (None, Some("p".into()))
    );
    assert_eq!(
        (s.target[3].clone(), s.producer[3].clone()),
        (Some("a".into()), None)
    );
}

fn arb_finding() -> impl Strategy<Value = Finding> {
    (
        0u8..14,
        proptest::option::of(0u8..3),
        proptest::option::of(0u8..3),
        0u64..1000,
    )
        .prop_map(|(c, t, p, count)| Finding {
            check: CheckCode::try_from(c).unwrap(),
            target: t.map(|t| TargetId::from(format!("t{t}").as_str())),
            producer: p.map(|p| Arc::from(format!("p{p}").as_str())),
            series: Some(SeriesKey::from("s")),
            t: Some(1),
            count,
            value: Some(1.0),
        })
}

fn batch_of(rows: Vec<Finding>) -> FindingBatch {
    let mut b = FindingBatch::default();
    rows.into_iter().for_each(|r| b.push(r));
    b
}

/// Add two summaries by summarizing their concatenation (rebuilt as findings).
fn merged(a: &CheckSummary, b: &CheckSummary) -> CheckSummary {
    let mut f = FindingBatch::default();
    for s in [a, b] {
        for i in 0..s.check.len() {
            f.push(Finding {
                check: s.check[i],
                target: s.target[i].clone(),
                producer: s.producer[i].clone(),
                series: None,
                t: None,
                count: s.count[i],
                value: None,
            });
        }
    }
    summarize(&f)
}

/// An independent oracle: a plain `BTreeMap` fold over the raw rows.
fn oracle(f: &FindingBatch) -> CheckSummary {
    let mut m: BTreeMap<(u8, Option<TargetId>, Option<Arc<str>>), u64> = BTreeMap::new();
    for i in 0..f.len() {
        *m.entry((f.check[i] as u8, f.target[i].clone(), f.producer[i].clone()))
            .or_insert(0) += f.count[i];
    }
    let mut out = CheckSummary::default();
    for ((c, t, p), n) in m {
        out.check.push(CheckCode::try_from(c).unwrap());
        out.target.push(t);
        out.producer.push(p);
        out.count.push(n);
    }
    out
}

proptest! {
    #[test]
    fn summary_counts_add_up(
        xs in proptest::collection::vec(arb_finding(), 0..30),
        ys in proptest::collection::vec(arb_finding(), 0..30),
    ) {
        let (a, b) = (batch_of(xs), batch_of(ys));
        let sa = summarize(&a);
        prop_assert_eq!(sa.count.iter().sum::<u64>(), a.count.iter().sum::<u64>());
        let mut both = a.clone();
        both.extend(b.clone());
        prop_assert_eq!(summarize(&both), merged(&sa, &summarize(&b)));
        prop_assert_eq!(summarize(&both), oracle(&both));
        // sorted by key, no duplicate keys
        let keys: Vec<_> = (0..sa.check.len())
            .map(|i| (sa.check[i] as u8, sa.target[i].clone(), sa.producer[i].clone()))
            .collect();
        prop_assert!(keys.windows(2).all(|w| w[0] < w[1]));
    }
}
