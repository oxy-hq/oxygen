//! Thin wrappers over the fakes that log every port call `run_world` makes into one shared
//! trace, and can expire the ledger's leases at a chosen call (a stalled run).

use crate::fakes::{FakeDefinitions, FakeEffects, FakeLedger, FakeSemantic, FakeStore};
use oxy_airdynamic::batch::{DecisionBatch, KeyedEffect, PredictionBatch, StateBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, CompiledWorld, DefinitionStore, EffectSink,
    PromotedWorlds, RunLedger, ScoreJob, StampOutcome,
};
use oxy_airdynamic::ports::semantic::{RowQuery, SemanticReader, StageRows};
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, DecisionKey, Prior, ReadScope, RunRef, StateQuery, SupportBins,
};
use oxy_airdynamic::rows::{CheckSummary, RunRows};
use oxy_airdynamic_wire::codes::WorldKind;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// The shared call log.
#[derive(Default)]
pub(super) struct Trace(Mutex<Vec<&'static str>>);

impl Trace {
    fn log(&self, op: &'static str) {
        self.0.lock().unwrap().push(op);
    }
    pub(super) fn ops(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
    pub(super) fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

/// The ledger, logged. [`TracedLedger::expire_at`] makes the next call of that name expire
/// every held lease first, once.
pub(super) struct TracedLedger {
    pub(super) inner: Arc<FakeLedger>,
    trace: Arc<Trace>,
    expire_at: Mutex<Option<&'static str>>,
    /// The watermark of every successful claim, in order.
    claimed: Mutex<Vec<Option<i64>>>,
    /// The watermark argument of every `advance`, in order.
    advanced: Mutex<Vec<i64>>,
}

impl TracedLedger {
    pub(super) fn new(inner: Arc<FakeLedger>, trace: Arc<Trace>) -> Self {
        Self {
            inner,
            trace,
            expire_at: Mutex::new(None),
            claimed: Mutex::new(vec![]),
            advanced: Mutex::new(vec![]),
        }
    }
    pub(super) fn expire_at(&self, op: &'static str) {
        *self.expire_at.lock().unwrap() = Some(op);
    }
    pub(super) fn claimed(&self) -> Vec<Option<i64>> {
        self.claimed.lock().unwrap().clone()
    }
    pub(super) fn advanced(&self) -> Vec<i64> {
        self.advanced.lock().unwrap().clone()
    }
    fn enter(&self, op: &'static str) {
        self.trace.log(op);
        let mut at = self.expire_at.lock().unwrap();
        if *at == Some(op) {
            *at = None;
            self.inner.expire();
        }
    }
}

#[async_trait::async_trait]
impl RunLedger for TracedLedger {
    async fn claim(&self, job: &ScoreJob) -> Result<ClaimOutcome, PortError> {
        self.enter("claim");
        let out = self.inner.claim(job).await?;
        if let ClaimOutcome::Claimed(c) = &out {
            self.claimed.lock().unwrap().push(c.watermark);
        }
        Ok(out)
    }
    async fn advance(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        watermark: i64,
    ) -> Result<AdvanceOutcome, PortError> {
        self.enter("advance");
        self.advanced.lock().unwrap().push(watermark);
        self.inner.advance(job, claim, watermark).await
    }
    async fn stamp(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        now_us: i64,
    ) -> Result<StampOutcome, PortError> {
        self.enter("stamp");
        self.inner.stamp(job, claim, now_us).await
    }
    async fn record_checks(&self, run: &RunRef, s: &CheckSummary) -> Result<(), PortError> {
        self.enter("record_checks");
        self.inner.record_checks(run, s).await
    }
}

/// The store, logged; keeps the last `committed` scope, every append's detection watermark
/// and every commit's payload.
pub(super) struct TracedStore {
    pub(super) inner: Arc<FakeStore>,
    trace: Arc<Trace>,
    scope: Mutex<Option<ReadScope>>,
    detection: Mutex<Vec<i64>>,
    commits: Mutex<Vec<CommitInfo>>,
    states: Mutex<Vec<StateBatch>>,
}

impl TracedStore {
    pub(super) fn new(inner: Arc<FakeStore>, trace: Arc<Trace>) -> Self {
        Self {
            inner,
            trace,
            scope: Mutex::new(None),
            detection: Mutex::new(vec![]),
            commits: Mutex::new(vec![]),
            states: Mutex::new(vec![]),
        }
    }
    pub(super) fn last_scope(&self) -> Option<ReadScope> {
        self.scope.lock().unwrap().clone()
    }
    pub(super) fn detection_watermarks(&self) -> Vec<i64> {
        self.detection.lock().unwrap().clone()
    }
    /// Every append's state batch, in order.
    pub(super) fn states(&self) -> Vec<StateBatch> {
        self.states.lock().unwrap().clone()
    }
    pub(super) fn commits(&self) -> Vec<CommitInfo> {
        self.commits.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl AirhouseStore for TracedStore {
    async fn committed(&self, s: &ReadScope) -> Result<Prior, PortError> {
        self.trace.log("committed");
        *self.scope.lock().unwrap() = Some(s.clone());
        self.inner.committed(s).await
    }
    async fn state_at(&self, q: &StateQuery) -> Result<StateBatch, PortError> {
        self.trace.log("state_at");
        self.inner.state_at(q).await
    }
    async fn support(
        &self,
        workspace_id: Uuid,
        world: &str,
        producers: &[Arc<str>],
    ) -> Result<Vec<SupportBins>, PortError> {
        self.trace.log("support");
        self.inner.support(workspace_id, world, producers).await
    }
    async fn predictions_by_id(
        &self,
        workspace_id: Uuid,
        world: &str,
        ids: &[[u8; 16]],
    ) -> Result<Vec<PredictionBatch>, PortError> {
        self.trace.log("predictions_by_id");
        self.inner.predictions_by_id(workspace_id, world, ids).await
    }
    async fn decisions_by_key(
        &self,
        workspace_id: Uuid,
        world: &str,
        world_kind: WorldKind,
        keys: &[DecisionKey],
    ) -> Result<DecisionBatch, PortError> {
        self.trace.log("decisions_by_key");
        self.inner
            .decisions_by_key(workspace_id, world, world_kind, keys)
            .await
    }
    async fn append(&self, run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError> {
        self.trace.log("append");
        self.detection
            .lock()
            .unwrap()
            .push(rows.detection.watermark);
        self.states.lock().unwrap().push(rows.state.clone());
        self.inner.append(run, rows).await
    }
    async fn commit(&self, run: &RunRef, c: &CommitInfo) -> Result<(), PortError> {
        self.trace.log("commit");
        self.commits.lock().unwrap().push(c.clone());
        self.inner.commit(run, c).await
    }
}

pub(super) struct TracedDefinitions {
    pub(super) inner: Arc<FakeDefinitions>,
    pub(super) trace: Arc<Trace>,
}

#[async_trait::async_trait]
impl DefinitionStore for TracedDefinitions {
    async fn load(
        &self,
        workspace_id: Uuid,
        revision: &str,
        world: &str,
    ) -> Result<Option<CompiledWorld>, PortError> {
        self.trace.log("load");
        self.inner.load(workspace_id, revision, world).await
    }
    async fn promoted_worlds(&self, workspace_id: Uuid) -> Result<PromotedWorlds, PortError> {
        self.trace.log("promoted_worlds");
        self.inner.promoted_worlds(workspace_id).await
    }
}

pub(super) struct TracedSemantic {
    pub(super) inner: Arc<FakeSemantic>,
    pub(super) trace: Arc<Trace>,
}

#[async_trait::async_trait]
impl SemanticReader for TracedSemantic {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError> {
        self.trace.log("rows");
        self.inner.rows(q).await
    }
}

pub(super) struct TracedEffects {
    pub(super) inner: Arc<FakeEffects>,
    pub(super) trace: Arc<Trace>,
}

#[async_trait::async_trait]
impl EffectSink for TracedEffects {
    async fn execute(&self, run: &RunRef, effects: &[KeyedEffect]) -> Result<(), PortError> {
        self.trace.log("execute");
        self.inner.execute(run, effects).await
    }
}
