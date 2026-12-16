//! The lifecycle batches (design §7.2, §10.2): a producer's input rows, a writer's decision
//! rows, per-level scores, data-check findings and the per-run summary, plus [`RunRows`], the
//! borrowed bundle one run hands to the store.

use crate::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, FeatureId, ObservationBatch, PredictionBatch,
    ScoreBatch, SeriesKey, StateBatch, TargetId, check_layout,
};
use crate::error::{KResult, KernelError, check_len};
use oxy_airdynamic_wire::codes::{CheckCode, CoverState, LevelMetric};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Long: one row per (prediction, metric, level), sorted by that key. K varies by producer, so
/// pinball cannot sit in `ScoreBatch` as `n × K`. `state` is `Some` exactly on `Coverage` rows.
#[derive(Debug, Clone, Default)]
pub struct ScoreLevels {
    pub prediction: Vec<[u8; 16]>,
    pub obs_observed_at: Vec<i64>,
    pub metric: Vec<LevelMetric>,
    pub level: Vec<f64>,
    pub value: Vec<f64>,
    pub state: Vec<Option<CoverState>>,
}

impl ScoreLevels {
    pub fn len(&self) -> usize {
        self.prediction.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Equal lengths, `state` set exactly on `Coverage` rows, rows strictly sorted by
    /// (prediction, metric, level): one row per key.
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        check_len("obs_observed_at", n, self.obs_observed_at.len())?;
        check_len("metric", n, self.metric.len())?;
        check_len("level", n, self.level.len())?;
        check_len("value", n, self.value.len())?;
        check_len("state", n, self.state.len())?;
        let bad_state =
            (0..n).find(|&i| (self.metric[i] == LevelMetric::Coverage) != self.state[i].is_some());
        if let Some(row) = bad_state {
            return Err(KernelError::InvalidRow {
                row,
                reason: "state is set exactly on coverage rows",
            });
        }
        let unsorted = (1..n).find(|&i| !self.in_order(i - 1, i));
        match unsorted {
            Some(row) => Err(KernelError::InvalidRow {
                row,
                reason: "rows not strictly sorted by (prediction, metric, level)",
            }),
            None => Ok(()),
        }
    }

    /// Row `a` sorts strictly before row `b`; an equal key or a NaN level is out of order.
    fn in_order(&self, a: usize, b: usize) -> bool {
        use std::cmp::Ordering::{Equal, Greater, Less};
        let by_key = self.prediction[a]
            .cmp(&self.prediction[b])
            .then(self.metric[a].cmp(&self.metric[b]));
        match by_key {
            Less => true,
            Greater => false,
            Equal => matches!(self.level[a].partial_cmp(&self.level[b]), Some(Less)),
        }
    }
}

/// One producer's rows as it hands them in: no prediction id, no horizon, no `backfill`, no
/// support violation (the writer computes those). The quantile, occurrence and point layout
/// rule is [`PredictionBatch`]'s.
#[derive(Debug, Clone)]
pub struct ProducerRows {
    pub producer: Arc<str>,
    pub target: Vec<TargetId>,
    pub entity: Vec<Arc<str>>,
    pub t: Vec<i64>,
    pub issued_at: Vec<i64>,
    pub model_version: Vec<Arc<str>>,
    pub config_hash: Vec<Arc<str>>,
    pub levels: Vec<f64>,
    pub q: Vec<f64>,
    pub point: Vec<Option<f64>>,
    pub prob: Vec<Option<f64>>,
    pub epistemic_sd: Vec<Option<f64>>,
    pub features: BTreeMap<FeatureId, Vec<f64>>,
    /// UTC micros each feature value became available to the producer, one entry per row,
    /// keyed like `features` (only for a column `features` carries). A missing column or a
    /// `None` means seen at issue (`issued_at`), which never leaks. A time after `issued_at` is
    /// a `Leak` and the row is refused (design §11.1, §12.5). The warehouse pull stamps
    /// nothing: only the producer's own stamps can leak.
    pub feature_available_at: BTreeMap<FeatureId, Vec<Option<i64>>>,
}

impl ProducerRows {
    pub fn len(&self) -> usize {
        self.target.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        check_len("entity", n, self.entity.len())?;
        check_len("t", n, self.t.len())?;
        check_len("issued_at", n, self.issued_at.len())?;
        check_len("model_version", n, self.model_version.len())?;
        check_len("config_hash", n, self.config_hash.len())?;
        check_len("point", n, self.point.len())?;
        check_len("prob", n, self.prob.len())?;
        check_len("epistemic_sd", n, self.epistemic_sd.len())?;
        check_layout(n, &self.levels, self.q.len(), (&self.prob, &self.point))?;
        self.features
            .values()
            .try_for_each(|col| check_len("features (one value per row)", n, col.len()))?;
        self.feature_available_at.iter().try_for_each(|(f, col)| {
            if !self.features.contains_key(f) {
                return Err(KernelError::shape(
                    "feature_available_at (a features column)",
                    0,
                    1,
                ));
            }
            check_len("feature_available_at (one time per row)", n, col.len())
        })
    }
}

/// A writer's decision input. No `recorded_at`, `first_seen` or `mutated`: the writer stamps
/// the clock and computes the flags, as it does for predictions. [`DecisionBatch`] is what it
/// stores.
#[derive(Debug, Clone, Default)]
pub struct DecisionRows {
    pub series: Vec<SeriesKey>,
    pub t: Vec<i64>,
    pub action: Vec<FeatureId>,
    pub recommended: Vec<Option<f64>>,
    pub taken: Vec<f64>,
    pub propensity: Vec<Option<f64>>,
    pub arm: Vec<Option<Arc<str>>>,
    pub policy_version: Vec<Arc<str>>,
}

impl DecisionRows {
    pub fn len(&self) -> usize {
        self.series.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        check_len("t", n, self.t.len())?;
        check_len("action", n, self.action.len())?;
        check_len("recommended", n, self.recommended.len())?;
        check_len("taken", n, self.taken.len())?;
        check_len("propensity", n, self.propensity.len())?;
        check_len("arm", n, self.arm.len())?;
        check_len("policy_version", n, self.policy_version.len())
    }
}

/// One data-check finding: the row a check fired on.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub check: CheckCode,
    pub target: Option<TargetId>,
    pub producer: Option<Arc<str>>,
    pub series: Option<SeriesKey>,
    pub t: Option<i64>,
    pub count: u64,
    pub value: Option<f64>,
}

/// Per-series detail of what the data checks found; written to the Airhouse `checks` table.
/// It carries entity keys and values, so it never goes to Oxy's Postgres: [`summarize`] is
/// what does.
#[derive(Debug, Clone, Default)]
pub struct FindingBatch {
    pub check: Vec<CheckCode>,
    pub target: Vec<Option<TargetId>>,
    pub producer: Vec<Option<Arc<str>>>,
    pub series: Vec<Option<SeriesKey>>,
    pub t: Vec<Option<i64>>,
    pub count: Vec<u64>,
    pub value: Vec<Option<f64>>,
}

impl FindingBatch {
    pub fn len(&self) -> usize {
        self.check.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn push(&mut self, f: Finding) {
        self.check.push(f.check);
        self.target.push(f.target);
        self.producer.push(f.producer);
        self.series.push(f.series);
        self.t.push(f.t);
        self.count.push(f.count);
        self.value.push(f.value);
    }
    /// Appends `other`'s rows after this batch's.
    pub fn extend(&mut self, other: FindingBatch) {
        self.check.extend(other.check);
        self.target.extend(other.target);
        self.producer.extend(other.producer);
        self.series.extend(other.series);
        self.t.extend(other.t);
        self.count.extend(other.count);
        self.value.extend(other.value);
    }
    pub fn check_shape(&self) -> KResult<()> {
        let n = self.len();
        check_len("target", n, self.target.len())?;
        check_len("producer", n, self.producer.len())?;
        check_len("series", n, self.series.len())?;
        check_len("t", n, self.t.len())?;
        check_len("count", n, self.count.len())?;
        check_len("value", n, self.value.len())
    }
}

/// What Oxy's Postgres keeps per run: one row per (check, target, producer), no entity key and
/// no value. Sorted by that key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckSummary {
    pub check: Vec<CheckCode>,
    pub target: Vec<Option<TargetId>>,
    pub producer: Vec<Option<Arc<str>>>,
    pub count: Vec<u64>,
}

type SummaryKey = (u8, Option<TargetId>, Option<Arc<str>>);

/// Groups `f` by (check, target, producer) and sums `count`; `series`, `t` and `value` are
/// dropped. The output is sorted by the key (check code, then target, then producer, `None`
/// first). Counts saturate rather than wrap.
pub fn summarize(f: &FindingBatch) -> CheckSummary {
    let mut groups: BTreeMap<SummaryKey, (CheckCode, u64)> = BTreeMap::new();
    for i in 0..f.len() {
        let key = (f.check[i] as u8, f.target[i].clone(), f.producer[i].clone());
        let slot = groups.entry(key).or_insert((f.check[i], 0));
        slot.1 = slot.1.saturating_add(f.count[i]);
    }
    let mut out = CheckSummary::default();
    for ((_, target, producer), (check, count)) in groups {
        out.check.push(check);
        out.target.push(target);
        out.producer.push(producer);
        out.count.push(count);
    }
    out
}

/// Everything one run hands the store, borrowed. Each `PredictionBatch` holds one level grid.
#[derive(Debug, Clone, Copy)]
pub struct RunRows<'a> {
    pub observations: &'a ObservationBatch,
    pub state: &'a StateBatch,
    pub decisions: &'a DecisionBatch,
    pub predictions: &'a [PredictionBatch],
    pub scores: &'a ScoreBatch,
    pub levels: &'a ScoreLevels,
    pub findings: &'a FindingBatch,
    pub detection: &'a DetectionBatch,
    pub actions: &'a ActionBatch,
}
