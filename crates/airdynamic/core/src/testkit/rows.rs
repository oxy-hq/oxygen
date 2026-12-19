//! Builders and readers for the value contracts: one row of each batch type, and the
//! projections the contracts compare (floats by `to_bits`).

use super::fixtures::{Owned, WORLD, series, stamp};
use crate::batch::{
    DecisionBatch, FeatureId, ModelRef, ObservationBatch, PredictionBatch, ScoreBatch, SeriesKey,
    StateBatch, TargetId,
};
use crate::ports::store::{DecisionKey, SupportBins};
use crate::rows::{Finding, FindingBatch, ScoreLevels};
use crate::support::{PairSummary, SupportParams, SupportSummary};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, CoverState, LevelMetric};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

/// Microsecond times before 1970, at 0, after 2100 and past what an `f64` holds exactly beside
/// a nanosecond count.
pub(super) const TIMES: [i64; 4] = [
    -1_000_000_000_000,
    0,
    4_102_444_800_000_001,
    1_734_480_000_123_456,
];

pub(super) fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|x| x.to_bits()).collect()
}

pub(super) fn opt_bits(v: Option<f64>) -> Option<u64> {
    v.map(f64::to_bits)
}

pub(super) fn id_of(n: usize) -> [u8; 16] {
    [n as u8 + 1; 16]
}

pub(super) fn producer(family: &str) -> ModelRef {
    ModelRef {
        model_id: Uuid::from_u128(0xBEEF),
        family: Arc::from(family),
        version: Arc::from("v7"),
        config_hash: Arc::from("cfg-1"),
    }
}

/// What a score row carries, besides the id it scores.
pub(super) struct ScoreSpec {
    pub(super) t: i64,
    pub(super) obs_version: [u8; 16],
    pub(super) obs_observed_at: i64,
    pub(super) pred_recorded_at: i64,
    pub(super) kind: CensorKind,
    pub(super) dist: Option<(f64, f64)>,
}

/// Appends one score row for `id`: with `dist` a distribution row (`log_score`, `z`), without
/// a point-only row. A `-inf` log score is a zero-mass row.
pub(super) fn push_score(s: &mut ScoreBatch, id: [u8; 16], spec: &ScoreSpec) {
    s.prediction.push(id);
    s.obs_version.push(spec.obs_version);
    s.obs_observed_at.push(spec.obs_observed_at);
    s.pred_recorded_at.push(spec.pred_recorded_at);
    s.series.push(series());
    s.group
        .push(Some(Arc::from("g")).filter(|_| spec.dist.is_some()));
    s.target.push(TargetId::from("units"));
    s.producer.push(producer("pusher"));
    s.horizon.push(2);
    s.issued_at.push(spec.pred_recorded_at);
    s.backfill.push(spec.dist.is_none());
    s.settled.push(true);
    s.t.push(spec.t);
    push_metrics(s, spec);
    s.kind.push(spec.kind);
    s.cover.credit.extend([1.0, 0.5]);
    s.cover.state.extend([CoverState::In, CoverState::Indet]);
    s.support_violation.push(1);
}

/// The metric columns of a score row: the part no read returns.
fn push_metrics(s: &mut ScoreBatch, spec: &ScoreSpec) {
    let (log_score, z) = spec.dist.map_or((None, None), |(l, z)| (Some(l), Some(z)));
    s.residual.push(-1.5);
    s.has_dist.push(spec.dist.is_some());
    s.z.push(z.filter(|_| log_score != Some(f64::NEG_INFINITY)));
    s.informative.push(true);
    s.log_score.push(log_score);
    s.zero_mass.push(log_score == Some(f64::NEG_INFINITY));
    s.pit_u.push(spec.dist.map(|_| 0.25));
    s.point.push(20.5);
    s.value_weight.push(spec.dist.map(|_| 0.75));
    s.y_ref.push(19.0);
}

pub(super) fn every_batch_rows() -> Owned {
    let (a, b) = (
        SeriesKey::new(WORLD, "units", "A"),
        SeriesKey::new(WORLD, "units", "B"),
    );
    let obs = ObservationBatch {
        series: vec![a.clone(), a.clone(), b.clone()],
        target: vec![TargetId::from("units"); 3],
        t: vec![1, 2, 3],
        lo: vec![5.0, 6.5, 7.25],
        hi: vec![5.0, 9.5, f64::INFINITY],
        kind: vec![CensorKind::Exact, CensorKind::Interval, CensorKind::Right],
        obs_version: vec![[1; 16], [2; 16], [3; 16]],
        observed_at: vec![TIMES[0], TIMES[2], TIMES[3]],
    };
    let state = StateBatch {
        series: vec![a.clone(), b.clone()],
        t: vec![1, 2],
        feature: vec![FeatureId::from("on_hand"), FeatureId::from("price")],
        value: vec![0.1 + 0.2, -3.5],
        available_at: vec![TIMES[1], TIMES[3]],
    };
    let decisions = DecisionBatch {
        series: vec![a.clone(), b.clone()],
        t: vec![1, 2],
        action: vec![FeatureId::from("order"), FeatureId::from("price")],
        recommended: vec![Some(3.5), None],
        taken: vec![4.0, 2.0],
        propensity: vec![Some(0.3), None],
        arm: vec![Some(Arc::from("arm-b")), None],
        policy_version: vec![Arc::from("p1"), Arc::from("p2")],
        recorded_at: vec![TIMES[3], TIMES[0]],
        first_seen: vec![true, false],
        mutated: vec![false, true],
    };
    let mut findings = FindingBatch::default();
    findings.push(Finding {
        check: CheckCode::Leak,
        target: Some(TargetId::from("units")),
        producer: Some(Arc::from("pusher")),
        series: Some(a.clone()),
        t: Some(1),
        count: 3,
        value: Some(0.5),
    });
    findings.push(Finding {
        check: CheckCode::Closed,
        target: None,
        producer: None,
        series: None,
        t: None,
        count: 1,
        value: None,
    });
    let predictions = vec![grid_predictions(&a, &b), point_predictions(&a)];
    Owned {
        obs,
        state,
        decisions,
        predictions,
        scores: Some(every_scores()),
        levels: every_levels(),
        findings,
        ..Owned::default()
    }
}

/// Two rows on a three-level grid: one with a point and an epistemic sd, one with neither.
pub(super) fn grid_predictions(a: &SeriesKey, b: &SeriesKey) -> PredictionBatch {
    PredictionBatch {
        id: vec![id_of(0), id_of(1)],
        series: vec![a.clone(), b.clone()],
        target: vec![TargetId::from("units"); 2],
        t: vec![1, 2],
        issued_at: vec![TIMES[0], TIMES[1]],
        recorded_at: vec![TIMES[2], TIMES[3]],
        horizon: vec![1, 7],
        producer: vec![producer("pusher"), producer("vendor")],
        levels: vec![0.1, 0.5, 0.9],
        q: vec![1.5, 2.5, 3.5, -1e-310, 0.0, f64::MAX],
        point: vec![Some(2.5), None],
        epistemic_sd: vec![Some(0.125), None],
        prob: vec![None, None],
        backfill: vec![true, false],
        support_violation: vec![5, 0],
    }
}

/// No levels: an occurrence row (`prob`) and a point-only row (`point`).
pub(super) fn point_predictions(a: &SeriesKey) -> PredictionBatch {
    PredictionBatch {
        id: vec![id_of(2), id_of(3)],
        series: vec![a.clone(), a.clone()],
        target: vec![TargetId::from("units"); 2],
        t: vec![3, 4],
        issued_at: vec![TIMES[1], TIMES[1]],
        recorded_at: vec![TIMES[2], TIMES[2]],
        horizon: vec![2, 2],
        producer: vec![producer("pusher"), producer("pusher")],
        levels: vec![],
        q: vec![],
        point: vec![None, Some(8.75)],
        epistemic_sd: vec![Some(1.0), None],
        prob: vec![Some(0.8), None],
        backfill: vec![false, true],
        support_violation: vec![0, 2],
    }
}

pub(super) fn every_scores() -> ScoreBatch {
    let mut s = ScoreBatch::empty(stamp());
    let dist = |l: f64| ScoreSpec {
        t: 1,
        obs_version: [1; 16],
        obs_observed_at: TIMES[0],
        pred_recorded_at: TIMES[2],
        kind: CensorKind::Exact,
        dist: Some((l, -0.5)),
    };
    push_score(&mut s, id_of(0), &dist(-1.25));
    let zero = ScoreSpec {
        t: 2,
        obs_version: [2; 16],
        obs_observed_at: TIMES[2],
        pred_recorded_at: TIMES[3],
        kind: CensorKind::Interval,
        dist: Some((f64::NEG_INFINITY, 0.0)),
    };
    push_score(&mut s, id_of(1), &zero);
    let point_only = ScoreSpec {
        t: 4,
        obs_version: [4; 16],
        obs_observed_at: TIMES[3],
        pred_recorded_at: TIMES[2],
        kind: CensorKind::Right,
        dist: None,
    };
    push_score(&mut s, id_of(3), &point_only);
    s.check_shape().unwrap();
    s
}

pub(super) fn every_levels() -> ScoreLevels {
    let rows = [
        (LevelMetric::Pinball, 0.1, 0.5, None),
        (LevelMetric::Pinball, 0.9, 0.25, None),
        (LevelMetric::Coverage, 0.5, 1.0, Some(CoverState::Out)),
    ];
    let mut l = ScoreLevels::default();
    for (metric, level, value, state) in rows {
        l.prediction.push(id_of(0));
        l.obs_observed_at.push(TIMES[0]);
        l.metric.push(metric);
        l.level.push(level);
        l.value.push(value);
        l.state.push(state);
    }
    l.check_shape().unwrap();
    l
}

pub(super) type ObsRow = (String, String, i64, u64, u64, u8, [u8; 16], i64);

pub(super) fn obs_rows(o: &ObservationBatch) -> BTreeMap<(String, String, i64), ObsRow> {
    (0..o.len())
        .map(|i| {
            let (tg, se) = (o.target[i].0.to_string(), o.series[i].0.to_string());
            let row = (
                tg.clone(),
                se.clone(),
                o.t[i],
                o.lo[i].to_bits(),
                o.hi[i].to_bits(),
                o.kind[i] as u8,
                o.obs_version[i],
                o.observed_at[i],
            );
            ((tg, se, o.t[i]), row)
        })
        .collect()
}

pub(super) type StateRow = (u64, i64);

pub(super) fn state_rows(s: &StateBatch) -> BTreeMap<(String, i64, String), StateRow> {
    (0..s.len())
        .map(|i| {
            let key = (
                s.series[i].0.to_string(),
                s.t[i],
                s.feature[i].0.to_string(),
            );
            (key, (s.value[i].to_bits(), s.available_at[i]))
        })
        .collect()
}

#[derive(Debug, PartialEq)]
pub(super) struct PredRow {
    series: String,
    target: String,
    t: i64,
    issued_at: i64,
    recorded_at: i64,
    horizon: u32,
    producer: ModelRef,
    levels: Vec<u64>,
    q: Vec<u64>,
    point: Option<u64>,
    epistemic_sd: Option<u64>,
    prob: Option<u64>,
    backfill: bool,
    support_violation: u16,
}

pub(super) fn pred_rows(batches: &[PredictionBatch]) -> BTreeMap<[u8; 16], PredRow> {
    let mut out = BTreeMap::new();
    for b in batches {
        let k = b.levels.len();
        for i in 0..b.len() {
            let row = PredRow {
                series: b.series[i].0.to_string(),
                target: b.target[i].0.to_string(),
                t: b.t[i],
                issued_at: b.issued_at[i],
                recorded_at: b.recorded_at[i],
                horizon: b.horizon[i],
                producer: b.producer[i].clone(),
                levels: bits(&b.levels),
                q: bits(&b.q[i * k..(i + 1) * k]),
                point: opt_bits(b.point[i]),
                epistemic_sd: opt_bits(b.epistemic_sd[i]),
                prob: opt_bits(b.prob[i]),
                backfill: b.backfill[i],
                support_violation: b.support_violation[i],
            };
            assert!(
                out.insert(b.id[i], row).is_none(),
                "a prediction id came back twice"
            );
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub(super) struct DecisionRow {
    recommended: Option<u64>,
    taken: u64,
    propensity: Option<u64>,
    arm: Option<String>,
    policy_version: String,
    recorded_at: i64,
    first_seen: bool,
    mutated: bool,
}

pub(super) fn decision_keys(d: &DecisionBatch) -> Vec<DecisionKey> {
    (0..d.len())
        .map(|i| DecisionKey {
            series: d.series[i].clone(),
            t: d.t[i],
            action: d.action[i].clone(),
        })
        .collect()
}

pub(super) fn decision_rows(d: &DecisionBatch) -> BTreeMap<DecisionKey, DecisionRow> {
    let keys = decision_keys(d);
    keys.into_iter()
        .enumerate()
        .map(|(i, key)| {
            let row = DecisionRow {
                recommended: opt_bits(d.recommended[i]),
                taken: d.taken[i].to_bits(),
                propensity: opt_bits(d.propensity[i]),
                arm: d.arm[i].as_ref().map(|a| a.to_string()),
                policy_version: d.policy_version[i].to_string(),
                recorded_at: d.recorded_at[i],
                first_seen: d.first_seen[i],
                mutated: d.mutated[i],
            };
            (key, row)
        })
        .collect()
}

pub(super) fn support_bins(producer: &str, with_pairs: bool) -> SupportBins {
    let f = |n: &str| FeatureId::from(n);
    let summary = SupportSummary {
        feature: vec![0, 0, 1],
        bin_lo: vec![0.0, 1.5, -2.25],
        bin_hi: vec![1.5, 3.0, 0.1 + 0.2],
        count: vec![40, 41, u64::from(u32::MAX) + 1],
        range_lo: vec![0.05, -2.2],
        range_hi: vec![2.95, 0.29],
    };
    SupportBins {
        producer: Arc::from(producer),
        model_version: Arc::from("v7"),
        features: vec![f("on_hand"), f("price")],
        params: SupportParams {
            bins: 20,
            tail: 0.005,
            n_min: 25,
        },
        summary,
        pairs: if with_pairs {
            vec![(f("order"), f("on_hand"))]
        } else {
            vec![]
        },
        pair_summary: with_pairs.then(|| PairSummary {
            pair: vec![0, 0],
            bin_lo: vec![0.0, 1.5],
            bin_hi: vec![1.5, 3.0],
            seen_lo: vec![1.0, 2.0],
            seen_hi: vec![4.0, 5.5],
        }),
    }
}
