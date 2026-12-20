//! The contract's shared fixtures: ids, run refs, one row of each batch and the append and
//! commit helpers.

use crate::batch::{
    ActionBatch, DecisionBatch, DetectionBatch, FeatureId, ModelRef, ObservationBatch,
    PredictionBatch, RunStamp, ScoreBatch, SeriesKey, StateBatch, TargetId,
};
use crate::ports::control::ScoreJob;
use crate::ports::store::{AirhouseStore, CommitInfo, ReadScope, RunKind, RunRef, Window};
use crate::rows::{FindingBatch, RunRows, ScoreLevels};
use oxy_airdynamic_wire::codes::{CensorKind, PredictionSource, WorldKind};
use std::sync::Arc;
use uuid::Uuid;

/// The fakes' workspace. Each `contract_*` takes its own workspace id and derives every run id
/// from it, so a shared, non-empty backend can run the suite with a fresh id per call.
pub const WS: Uuid = Uuid::from_u128(0xA1);
pub const WORLD: &str = "contract_world";
pub(crate) const PRED: [u8; 16] = [7; 16];

pub fn stamp() -> RunStamp {
    RunStamp {
        revision: "rev-1".into(),
        module_build: "build-1".into(),
        kernel: Arc::from("test"),
        world_kind: WorldKind::Real,
    }
}

pub fn run_ref(ws: Uuid, run_id: &str, kind: RunKind) -> RunRef {
    RunRef {
        run_id: Arc::from(run_id),
        kind,
        workspace_id: ws,
        world: Arc::from(WORLD),
        stamp: stamp(),
        source: PredictionSource::Warehouse,
        written_at_us: 1,
        grain: None,
    }
}

/// [`run_ref`] whose rows are written at `written_at_us` (the run's clock reading).
pub fn run_at(ws: Uuid, run_id: &str, written_at_us: i64) -> RunRef {
    RunRef {
        written_at_us,
        ..run_ref(ws, run_id, RunKind::Score)
    }
}

pub fn job(ws: Uuid) -> ScoreJob {
    ScoreJob {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        force_from: None,
    }
}

/// A scope over every step, for reads that only need the world.
pub fn scope_all(ws: Uuid) -> ReadScope {
    scope(ws, i64::MIN, i64::MAX)
}

pub(crate) fn scope(ws: Uuid, from: i64, to: i64) -> ReadScope {
    ReadScope {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        window: Window {
            from,
            to,
            settled_through: to,
        },
        obs_from: from,
        warehouse_issued_from_us: 0,
        warehouse_issued_to_us: 0,
        first_seen: vec![],
    }
}

pub(crate) fn series() -> SeriesKey {
    SeriesKey::new(WORLD, "units", "A")
}

pub(crate) fn one_obs(lo: f64, observed_at: i64) -> ObservationBatch {
    ObservationBatch {
        series: vec![series()],
        target: vec![TargetId::from("units")],
        t: vec![10],
        lo: vec![lo],
        hi: vec![lo],
        kind: vec![CensorKind::Exact],
        obs_version: vec![[lo as u8; 16]],
        observed_at: vec![observed_at],
    }
}

pub(crate) fn one_prediction() -> PredictionBatch {
    PredictionBatch {
        id: vec![PRED],
        series: vec![series()],
        target: vec![TargetId::from("units")],
        t: vec![10],
        issued_at: vec![5],
        recorded_at: vec![6],
        horizon: vec![1],
        producer: vec![ModelRef {
            model_id: Uuid::from_u128(1),
            family: Arc::from("pusher"),
            version: Arc::from("v1"),
            config_hash: Arc::from(""),
        }],
        levels: vec![0.5],
        q: vec![20.0],
        point: vec![None],
        epistemic_sd: vec![None],
        prob: vec![None],
        backfill: vec![false],
        support_violation: vec![0],
    }
}

pub(crate) fn one_decision() -> DecisionBatch {
    DecisionBatch {
        series: vec![series()],
        t: vec![10],
        action: vec![FeatureId::from("order")],
        recommended: vec![Some(3.0)],
        taken: vec![3.0],
        propensity: vec![None],
        arm: vec![None],
        policy_version: vec![Arc::from("p1")],
        recorded_at: vec![6],
        first_seen: vec![true],
        mutated: vec![false],
    }
}

pub(crate) fn one_state() -> StateBatch {
    StateBatch {
        series: vec![series()],
        t: vec![4],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![9.0],
        available_at: vec![4],
    }
}

/// One score row for [`PRED`], scored against `obs_version` observed at `obs_observed_at`.
pub(crate) fn one_score(obs_version: [u8; 16], obs_observed_at: i64) -> ScoreBatch {
    let mut s = ScoreBatch::empty(stamp());
    s.prediction.push(PRED);
    s.obs_version.push(obs_version);
    s.obs_observed_at.push(obs_observed_at);
    s.pred_recorded_at.push(one_prediction().recorded_at[0]);
    s.series.push(series());
    s.group.push(None);
    s.target.push(TargetId::from("units"));
    s.producer.push(one_prediction().producer[0].clone());
    s.horizon.push(1);
    s.issued_at.push(5);
    s.backfill.push(false);
    s.settled.push(true);
    s.t.push(10);
    s.residual.push(0.0);
    s.has_dist.push(false);
    s.z.push(None);
    s.informative.push(true);
    s.log_score.push(None);
    s.zero_mass.push(false);
    s.pit_u.push(None);
    s.point.push(20.0);
    s.value_weight.push(None);
    s.y_ref.push(20.0);
    s.kind.push(CensorKind::Exact);
    s.support_violation.push(0);
    s
}

/// Owned batches a test lends to [`RunRows`].
#[derive(Default)]
pub(crate) struct Owned {
    pub(crate) obs: ObservationBatch,
    pub(crate) state: StateBatch,
    pub(crate) decisions: DecisionBatch,
    pub(crate) predictions: Vec<PredictionBatch>,
    pub(crate) scores: Option<ScoreBatch>,
    pub(crate) levels: ScoreLevels,
    pub(crate) findings: FindingBatch,
    pub(crate) detection: DetectionBatch,
    pub(crate) actions: ActionBatch,
}

impl Owned {
    pub(crate) fn rows<'a>(&'a self, empty_scores: &'a ScoreBatch) -> RunRows<'a> {
        RunRows {
            observations: &self.obs,
            state: &self.state,
            decisions: &self.decisions,
            predictions: &self.predictions,
            scores: self.scores.as_ref().unwrap_or(empty_scores),
            levels: &self.levels,
            findings: &self.findings,
            detection: &self.detection,
            actions: &self.actions,
        }
    }
}

pub(crate) async fn append(store: &dyn AirhouseStore, run: &RunRef, owned: &Owned) {
    let empty = ScoreBatch::empty(stamp());
    store.append(run, &owned.rows(&empty)).await.unwrap();
}

pub(crate) async fn commit(store: &dyn AirhouseStore, run: &RunRef, at: i64) {
    let info = CommitInfo {
        watermark: None,
        committed_at_us: at,
    };
    store.commit(run, &info).await.unwrap();
}
