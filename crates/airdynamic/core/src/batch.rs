//! Boundary types (design §7.2): plain columnar structs over std types.
//!
//! Every `t` is grain steps since epoch in the world's timezone; `issued_at` is UTC micros.
//! `WorldDef` is the wire crate's, not redefined here. `config_hash` lives in [`ModelRef`].

use crate::cusum::{CusumState, Hit};
use crate::error::{KResult, KernelError, check_len};
use crate::lag1::{Lag1State, Lag1Test};
use crate::ports::TrustLevel;
use crate::score::CoverageOut;
use oxy_airdynamic_wire::codes::{CensorKind, Verdict, WorldKind};
use std::sync::Arc;

/// `"world|target|entity"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SeriesKey(pub Arc<str>);
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TargetId(pub Arc<str>);
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FeatureId(pub Arc<str>);
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(pub Arc<str>);

macro_rules! from_str {
    ($($t:ident),+) => {$(
        impl From<&str> for $t {
            fn from(s: &str) -> Self {
                Self(Arc::from(s))
            }
        }
    )+};
}
from_str!(SeriesKey, TargetId, FeatureId, EventId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DetectorMode {
    Live,
    Replay,
}

/// The registry's `model_id` plus producer family, version and `config_hash`, denormalised.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModelRef {
    pub model_id: uuid::Uuid,
    pub family: Arc<str>,
    pub version: Arc<str>,
    pub config_hash: Arc<str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStamp {
    pub revision: String,
    pub module_build: String,
    pub kernel: &'static str,
    pub world_kind: WorldKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DetectorKey {
    pub world_kind: WorldKind,
    pub series: SeriesKey,
    pub target: TargetId,
    pub producer_family: Arc<str>,
    pub horizon: u32,
    pub mode: DetectorMode,
}

fn all_len(n: usize, cols: &[(&'static str, usize)]) -> KResult<()> {
    cols.iter().try_for_each(|&(w, l)| check_len(w, n, l))
}

#[derive(Debug, Clone)]
pub struct ObservationBatch {
    pub series: Vec<SeriesKey>,
    pub target: Vec<TargetId>,
    pub t: Vec<i64>,
    pub lo: Vec<f64>,
    pub hi: Vec<f64>,
    pub kind: Vec<CensorKind>,
    pub obs_version: Vec<[u8; 16]>,
}

impl ObservationBatch {
    pub fn len(&self) -> usize {
        self.series.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        all_len(
            self.len(),
            &[
                ("target", self.target.len()),
                ("t", self.t.len()),
                ("lo", self.lo.len()),
                ("hi", self.hi.len()),
                ("kind", self.kind.len()),
                ("obs_version", self.obs_version.len()),
            ],
        )
    }
}

/// Long: one row per feature value (C, M, A, R and derived).
#[derive(Debug, Clone)]
pub struct StateBatch {
    pub series: Vec<SeriesKey>,
    pub t: Vec<i64>,
    pub feature: Vec<FeatureId>,
    pub value: Vec<f64>,
    pub available_at: Vec<i64>,
}

impl StateBatch {
    pub fn len(&self) -> usize {
        self.series.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        all_len(
            self.len(),
            &[
                ("t", self.t.len()),
                ("feature", self.feature.len()),
                ("value", self.value.len()),
                ("available_at", self.available_at.len()),
            ],
        )
    }
}

#[derive(Debug, Clone)]
pub struct EventBatch {
    pub event: Vec<EventId>,
    pub series: Vec<SeriesKey>,
    pub t: Vec<i64>,
    pub threshold: Vec<f64>,
    pub lost_lo: Vec<f64>,
    pub lost_hi: Vec<f64>,
}

impl EventBatch {
    pub fn len(&self) -> usize {
        self.event.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        all_len(
            self.len(),
            &[
                ("series", self.series.len()),
                ("t", self.t.len()),
                ("threshold", self.threshold.len()),
                ("lost_lo", self.lost_lo.len()),
                ("lost_hi", self.lost_hi.len()),
            ],
        )
    }
}

#[derive(Debug, Clone)]
pub struct DecisionBatch {
    pub series: Vec<SeriesKey>,
    pub t: Vec<i64>,
    pub action: Vec<FeatureId>,
    pub recommended: Vec<Option<f64>>,
    pub taken: Vec<f64>,
    pub propensity: Vec<Option<f64>>,
    pub arm: Vec<Option<Arc<str>>>,
    pub policy_version: Vec<Arc<str>>,
    /// UTC micros the decision was recorded (input to `decision_mutations`).
    pub recorded_at: Vec<i64>,
    pub first_seen: Vec<bool>,
    /// The logged decision was changed after `first_seen`.
    pub mutated: Vec<bool>,
}

impl DecisionBatch {
    pub fn len(&self) -> usize {
        self.series.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        all_len(
            self.len(),
            &[
                ("t", self.t.len()),
                ("action", self.action.len()),
                ("recommended", self.recommended.len()),
                ("taken", self.taken.len()),
                ("propensity", self.propensity.len()),
                ("arm", self.arm.len()),
                ("policy_version", self.policy_version.len()),
                ("recorded_at", self.recorded_at.len()),
                ("first_seen", self.first_seen.len()),
                ("mutated", self.mutated.len()),
            ],
        )
    }
}

/// `levels` are shared (`K`); `q` is `n × K` row-major. With `levels` and `q` empty each row
/// is either an occurrence row (`prob` set, `point` unset) or a point-only row (`point` set,
/// `prob` unset; design §8.2: no F, so residual and error metrics only). With `levels` set no
/// row carries `prob`.
#[derive(Debug, Clone)]
pub struct PredictionBatch {
    pub id: Vec<[u8; 16]>,
    pub series: Vec<SeriesKey>,
    pub t: Vec<i64>,
    pub issued_at: Vec<i64>,
    pub horizon: Vec<u32>,
    pub producer: Vec<ModelRef>,
    pub levels: Vec<f64>,
    pub q: Vec<f64>,
    pub point: Vec<Option<f64>>,
    pub epistemic_sd: Vec<Option<f64>>,
    pub prob: Vec<Option<f64>>,
    pub backfill: Vec<bool>,
    /// Set at record time (design §10.1).
    pub support_violation: Vec<u16>,
}

impl PredictionBatch {
    pub fn len(&self) -> usize {
        self.id.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        all_len(
            n,
            &[
                ("series", self.series.len()),
                ("t", self.t.len()),
                ("issued_at", self.issued_at.len()),
                ("horizon", self.horizon.len()),
                ("producer", self.producer.len()),
                ("point", self.point.len()),
                ("epistemic_sd", self.epistemic_sd.len()),
                ("prob", self.prob.len()),
                ("backfill", self.backfill.len()),
                ("support_violation", self.support_violation.len()),
            ],
        )?;
        check_len("q", n * self.levels.len(), self.q.len())?;
        if !self.levels.is_empty() {
            // quantile layout: no row carries an occurrence probability
            let got = self.prob.iter().filter(|p| p.is_some()).count();
            return check_len("prob (unset when levels is set)", 0, got);
        }
        // no levels: each row is an occurrence (prob) or point-only (point), exactly one
        let one = self
            .prob
            .iter()
            .zip(&self.point)
            .filter(|(p, q)| p.is_some() != q.is_some())
            .count();
        check_len("prob xor point (when levels is empty)", n, one)
    }
}

/// `cover.credit` and `cover.state` are `n × L` row-major.
#[derive(Debug, Clone)]
pub struct ScoreBatch {
    pub prediction: Vec<[u8; 16]>,
    pub obs_version: Vec<[u8; 16]>,
    /// Reader order: this, then `scored_at` (design §10.2).
    pub obs_observed_at: Vec<i64>,
    pub series: Vec<SeriesKey>,
    pub group: Vec<Option<Arc<str>>>,
    pub target: Vec<TargetId>,
    pub producer: Vec<ModelRef>,
    pub horizon: Vec<u32>,
    pub issued_at: Vec<i64>,
    pub backfill: Vec<bool>,
    pub settled: Vec<bool>,
    pub t: Vec<i64>,
    pub residual: Vec<f64>,
    /// `false` on a point-only row: no F, so `z` and `log_score` are `None` and the row's
    /// `cover` entries are placeholders consumers ignore (design §8.2: NULL).
    pub has_dist: Vec<bool>,
    pub z: Vec<Option<f64>>,
    pub informative: Vec<bool>,
    pub log_score: Vec<Option<f64>>,
    pub cover: CoverageOut,
    pub support_violation: Vec<u16>,
    pub stamp: RunStamp,
}

impl ScoreBatch {
    pub fn len(&self) -> usize {
        self.prediction.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        all_len(
            n,
            &[
                ("obs_version", self.obs_version.len()),
                ("obs_observed_at", self.obs_observed_at.len()),
                ("series", self.series.len()),
                ("group", self.group.len()),
                ("target", self.target.len()),
                ("producer", self.producer.len()),
                ("horizon", self.horizon.len()),
                ("issued_at", self.issued_at.len()),
                ("backfill", self.backfill.len()),
                ("settled", self.settled.len()),
                ("t", self.t.len()),
                ("residual", self.residual.len()),
                ("has_dist", self.has_dist.len()),
                ("z", self.z.len()),
                ("informative", self.informative.len()),
                ("log_score", self.log_score.len()),
                ("support_violation", self.support_violation.len()),
            ],
        )?;
        check_len(
            "cover.state",
            self.cover.credit.len(),
            self.cover.state.len(),
        )?;
        let dist_free = (0..n)
            .find(|&i| !self.has_dist[i] && (self.z[i].is_some() || self.log_score[i].is_some()));
        if let Some(row) = dist_free {
            return Err(KernelError::InvalidRow {
                row,
                reason: "point-only row carries z or log_score",
            });
        }
        if n == 0 {
            check_len("cover.credit", 0, self.cover.credit.len())
        } else if self.cover.credit.len() % n != 0 {
            Err(KernelError::shape(
                "cover.credit (n x L)",
                n,
                self.cover.credit.len(),
            ))
        } else {
            Ok(())
        }
    }
}

/// Three row lists. Each hit's `key_idx` indexes `cusum` (the detector key it fired on).
#[derive(Debug, Clone)]
pub struct DetectionBatch {
    pub hits: Vec<Hit>,
    pub cusum: Vec<(DetectorKey, CusumState)>,
    pub lag1: Vec<(DetectorKey, Lag1State, Lag1Test)>,
    pub watermark: i64,
}

impl DetectionBatch {
    /// Rows across all three lists.
    pub fn len(&self) -> usize {
        self.hits.len() + self.cusum.len() + self.lag1.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Every hit's `key_idx` is below `cusum.len()`.
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.cusum.len();
        match self.hits.iter().find(|h| h.key_idx as usize >= n) {
            Some(h) => Err(KernelError::shape(
                "hits.key_idx (an index into cusum)",
                n,
                h.key_idx as usize,
            )),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventVerdict {
    pub event: EventId,
    pub series: SeriesKey,
    pub t: i64,
    pub verdict: Verdict,
    pub lost_lo: f64,
    pub lost_hi: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyedEffect {
    pub effect_key: String,
    pub kind: Arc<str>,
    /// JSON text.
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustFlag {
    pub series: SeriesKey,
    pub target: TargetId,
    pub producer_family: Arc<str>,
    pub level: TrustLevel,
    pub reason: Arc<str>,
}

#[derive(Debug, Clone)]
pub struct ActionBatch {
    pub verdicts: Vec<EventVerdict>,
    pub effects: Vec<KeyedEffect>,
    pub trust: Vec<TrustFlag>,
}

impl ActionBatch {
    pub fn len(&self) -> usize {
        self.verdicts.len() + self.effects.len() + self.trust.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Three independent row lists; nothing can be out of shape.
    pub fn check_shape(&self) -> KResult<()> {
        Ok(())
    }
}
