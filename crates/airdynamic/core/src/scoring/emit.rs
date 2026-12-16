//! One score row in memory, and the two sorted batches the rows become.

use super::{Ctx, Obs};
use crate::batch::{ModelRef, RunStamp, ScoreBatch, SeriesKey, TargetId};
use crate::rows::ScoreLevels;
use oxy_airdynamic_wire::codes::{CensorKind, CoverState, LevelMetric};
use std::sync::Arc;

/// What a row is, before it meets its observation.
#[derive(Debug, Clone)]
pub(crate) struct Head {
    pub id: [u8; 16],
    pub series: SeriesKey,
    pub target: TargetId,
    pub producer: ModelRef,
    pub horizon: u32,
    pub issued_at: i64,
    /// The prediction version scored: its `recorded_at` (a reference's `issued_at`).
    pub pred_recorded_at: i64,
    pub backfill: bool,
    pub t: i64,
    pub support_violation: u16,
}

/// One per-level value: (metric, level, value, coverage state).
pub(super) type Level = (LevelMetric, f64, f64, Option<CoverState>);

/// One score row: every `ScoreBatch` column, its `n × L` cover cells and its level rows.
#[derive(Debug, Clone)]
pub(super) struct Row {
    pub head: Head,
    pub obs_version: [u8; 16],
    pub obs_observed_at: i64,
    pub group: Option<Arc<str>>,
    pub settled: bool,
    pub kind: CensorKind,
    pub value_weight: Option<f64>,
    pub y_ref: f64,
    pub residual: f64,
    pub point: f64,
    pub has_dist: bool,
    pub z: Option<f64>,
    pub informative: bool,
    pub log_score: Option<f64>,
    pub zero_mass: bool,
    pub pit_u: Option<f64>,
    pub credit: Vec<f64>,
    pub state: Vec<CoverState>,
    pub levels: Vec<Level>,
}

/// The cover cells of a row with no distribution: placeholders consumers ignore (§8.2: NULL).
const NO_CREDIT: f64 = 0.0;
const NO_STATE: CoverState = CoverState::Indet;

impl Row {
    /// A row with no distribution yet: the observation's columns filled, `point` and
    /// `residual` zero, every distribution column empty and `L` placeholder cover cells. Its
    /// observation is scoreable, so it is informative.
    pub fn new(cx: &Ctx, head: Head, obs: &Obs) -> Self {
        let key = (head.series.clone(), head.t);
        let l = cx.c.world.def.scoring.coverage.len();
        let settled = head.t <= cx.c.window.settled_through && obs.kind != CensorKind::Unsettled;
        Self {
            obs_version: obs.version,
            obs_observed_at: obs.observed_at,
            group: cx.c.l1.groups.get(&key).cloned(),
            settled,
            kind: obs.kind,
            value_weight: cx.c.l1.weights.get(&key).copied(),
            y_ref: obs.y_bar(),
            residual: 0.0,
            point: 0.0,
            has_dist: false,
            z: None,
            informative: true,
            log_score: None,
            zero_mass: false,
            pit_u: None,
            credit: vec![NO_CREDIT; l],
            state: vec![NO_STATE; l],
            levels: Vec::new(),
            head,
        }
    }

    fn sort_key(&self) -> (&TargetId, &SeriesKey, i64, [u8; 16]) {
        let h = &self.head;
        (&h.target, &h.series, h.t, h.id)
    }
}

/// The rows as a `ScoreBatch` sorted by (target, series, `t`, id) and their `ScoreLevels`
/// sorted by (prediction, metric, level).
pub(super) fn batches(mut rows: Vec<Row>, stamp: RunStamp) -> (ScoreBatch, ScoreLevels) {
    rows.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let mut s = ScoreBatch::empty(stamp);
    let mut levels: Vec<([u8; 16], i64, Level)> = Vec::new();
    for r in rows {
        levels.extend(r.levels.iter().map(|&l| (r.head.id, r.obs_observed_at, l)));
        push_row(&mut s, r);
    }
    levels.sort_by(|a, b| {
        (a.0, a.2.0)
            .cmp(&(b.0, b.2.0))
            .then(a.2.1.total_cmp(&b.2.1))
    });
    let mut out = ScoreLevels::default();
    for (id, at, (metric, level, value, state)) in levels {
        out.prediction.push(id);
        out.obs_observed_at.push(at);
        out.metric.push(metric);
        out.level.push(level);
        out.value.push(value);
        out.state.push(state);
    }
    (s, out)
}

fn push_row(s: &mut ScoreBatch, r: Row) {
    let h = r.head;
    s.prediction.push(h.id);
    s.obs_version.push(r.obs_version);
    s.obs_observed_at.push(r.obs_observed_at);
    s.pred_recorded_at.push(h.pred_recorded_at);
    s.series.push(h.series);
    s.group.push(r.group);
    s.target.push(h.target);
    s.producer.push(h.producer);
    s.horizon.push(h.horizon);
    s.issued_at.push(h.issued_at);
    s.backfill.push(h.backfill);
    s.settled.push(r.settled);
    s.t.push(h.t);
    s.residual.push(r.residual);
    s.has_dist.push(r.has_dist);
    s.z.push(r.z);
    s.informative.push(r.informative);
    s.log_score.push(r.log_score);
    s.zero_mass.push(r.zero_mass);
    s.pit_u.push(r.pit_u);
    s.point.push(r.point);
    s.value_weight.push(r.value_weight);
    s.y_ref.push(r.y_ref);
    s.kind.push(r.kind);
    s.cover.credit.extend(r.credit);
    s.cover.state.extend(r.state);
    s.support_violation.push(h.support_violation);
}
