//! The Airhouse store: every appended row kept with its run, readers that see committed runs
//! only and dedupe per design §10.2 (the readers are in `store_read`).

use super::store_read::{self as read, Visible};
use oxy_airdynamic::batch::{
    DecisionBatch, ObservationBatch, PredictionBatch, ScoreBatch, StateBatch,
};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, DecisionKey, Prior, ReadScope, RunRef, StateQuery, SupportBins,
};
use oxy_airdynamic::rows::{FindingBatch, RunRows, ScoreLevels};
use oxy_airdynamic_wire::codes::{CensorKind, WorldKind};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// One `append` call, owned. Its write time is `run.written_at_us`, the engine's.
#[derive(Debug, Clone)]
pub(crate) struct Appended {
    pub(crate) run: RunRef,
    pub(crate) observations: ObservationBatch,
    pub(crate) state: StateBatch,
    pub(crate) decisions: DecisionBatch,
    pub(crate) predictions: Vec<PredictionBatch>,
    pub(crate) scores: ScoreBatch,
    pub(crate) levels: ScoreLevels,
    pub(crate) findings: FindingBatch,
    /// Detector and action rows have no reader until phase 1b; only their count is kept.
    other_rows: usize,
}

#[derive(Default)]
struct Inner {
    appended: Vec<Appended>,
    commits: BTreeMap<Arc<str>, CommitInfo>,
    /// The runs committed, in commit order (a repeat commit is not listed again).
    committed_runs: Vec<RunRef>,
    support: Vec<(Uuid, Arc<str>, SupportBins)>,
    /// Every port call, by method name, in call order.
    ops: Vec<&'static str>,
}

impl Inner {
    fn visible(&self, workspace_id: Uuid, world: &str, kind: Option<WorldKind>) -> Visible<'_> {
        self.appended
            .iter()
            .filter(|a| self.commits.contains_key(&a.run.run_id))
            .filter(|a| a.run.workspace_id == workspace_id && &*a.run.world == world)
            .filter(|a| kind.is_none_or(|k| a.run.stamp.world_kind == k))
            .collect()
    }

    /// The newest bins (the last put) per (producer, model version) of `workspace_id`'s
    /// `world` that `keep` accepts, by that key.
    fn newest_support(
        &self,
        workspace_id: Uuid,
        world: &str,
        keep: impl Fn(&SupportBins) -> bool,
    ) -> Vec<SupportBins> {
        let mut newest = BTreeMap::new();
        let rows = self
            .support
            .iter()
            .filter(|(ws, w, b)| *ws == workspace_id && &**w == world && keep(b));
        for (.., b) in rows {
            newest.insert((b.producer.clone(), b.model_version.clone()), b.clone());
        }
        newest.into_values().collect()
    }
}

/// Keeps every append with its run; readers see committed runs only. Write times are the
/// runs' own `written_at_us`: the store reads no clock.
#[derive(Default)]
pub(crate) struct FakeStore {
    inner: Mutex<Inner>,
    committed_reads: AtomicUsize,
}

impl FakeStore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Every port call so far, by method name, in call order.
    pub(crate) fn ops(&self) -> Vec<&'static str> {
        self.inner.lock().unwrap().ops.clone()
    }

    /// The runs committed so far, in commit order.
    pub(crate) fn committed_runs(&self) -> Vec<RunRef> {
        self.inner.lock().unwrap().committed_runs.clone()
    }

    /// The winning score row's kind and `obs_version` per prediction over the committed runs
    /// of (`workspace_id`, `world`), by the store's score dedupe.
    pub(crate) fn scored(
        &self,
        workspace_id: Uuid,
        world: &str,
    ) -> BTreeMap<[u8; 16], (CensorKind, [u8; 16])> {
        let inner = self.inner.lock().unwrap();
        read::winning_scores(&inner.visible(workspace_id, world, None))
    }

    /// Every append so far (a repeat append under one run id is not kept), committed or not,
    /// in append order.
    pub(crate) fn appended(&self) -> Vec<Appended> {
        self.inner.lock().unwrap().appended.clone()
    }

    /// How many times `committed` ran.
    pub(crate) fn committed_reads(&self) -> usize {
        self.committed_reads.load(Ordering::SeqCst)
    }

    /// The `checks` detail rows `run_id` appended, committed or not, in append order.
    pub(crate) fn checks(&self, run_id: &str) -> FindingBatch {
        let inner = self.inner.lock().unwrap();
        let mut out = FindingBatch::default();
        for a in inner.appended.iter().filter(|a| &*a.run.run_id == run_id) {
            out.extend(a.findings.clone());
        }
        out
    }

    /// Every row `run_id` appended, of every table, committed or not.
    pub(crate) fn rows_in(&self, run_id: &str) -> usize {
        let inner = self.inner.lock().unwrap();
        let of = |a: &Appended| {
            let predictions: usize = a.predictions.iter().map(PredictionBatch::len).sum();
            a.observations.len()
                + a.state.len()
                + a.decisions.len()
                + predictions
                + a.scores.len()
                + a.levels.len()
                + a.findings.len()
                + a.other_rows
        };
        inner
            .appended
            .iter()
            .filter(|a| &*a.run.run_id == run_id)
            .map(of)
            .sum()
    }

    /// Support bins as the weekly support task writes them.
    pub(crate) fn put_support(&self, workspace_id: Uuid, world: &str, bins: SupportBins) {
        let row = (workspace_id, Arc::from(world), bins);
        self.inner.lock().unwrap().support.push(row);
    }
}

#[async_trait::async_trait]
impl AirhouseStore for FakeStore {
    async fn committed(&self, s: &ReadScope) -> Result<Prior, PortError> {
        self.committed_reads.fetch_add(1, Ordering::SeqCst);
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("committed");
        let runs = inner.visible(s.workspace_id, &s.world, Some(s.world_kind));
        let mut prior = read::prior(&runs, s);
        prior.support = inner.newest_support(s.workspace_id, &s.world, |_| true);
        Ok(prior)
    }

    async fn state_at(&self, q: &StateQuery) -> Result<StateBatch, PortError> {
        if q.series.len() != q.as_of_us.len() {
            return Err(PortError::Refused(
                "series and as_of_us differ in length".into(),
            ));
        }
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("state_at");
        let runs = inner.visible(q.workspace_id, &q.world, Some(q.world_kind));
        Ok(read::state_at(&runs, q))
    }

    async fn support(
        &self,
        workspace_id: Uuid,
        world: &str,
        producers: &[Arc<str>],
    ) -> Result<Vec<SupportBins>, PortError> {
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("support");
        Ok(inner.newest_support(workspace_id, world, |b| producers.contains(&b.producer)))
    }

    async fn predictions_by_id(
        &self,
        workspace_id: Uuid,
        world: &str,
        ids: &[[u8; 16]],
    ) -> Result<Vec<PredictionBatch>, PortError> {
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("predictions_by_id");
        let runs = inner.visible(workspace_id, world, None);
        Ok(read::newest_predictions(&runs, |_, p, i| {
            ids.contains(&p.id[i])
        }))
    }

    async fn decisions_by_key(
        &self,
        workspace_id: Uuid,
        world: &str,
        world_kind: WorldKind,
        keys: &[DecisionKey],
    ) -> Result<DecisionBatch, PortError> {
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("decisions_by_key");
        let runs = inner.visible(workspace_id, world, Some(world_kind));
        Ok(read::decisions(&runs, |d, i| {
            keys.iter()
                .any(|k| k.series == d.series[i] && k.t == d.t[i] && k.action == d.action[i])
        }))
    }

    async fn append(&self, run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError> {
        let appended = Appended {
            run: run.clone(),
            observations: rows.observations.clone(),
            state: rows.state.clone(),
            decisions: rows.decisions.clone(),
            predictions: rows.predictions.to_vec(),
            scores: rows.scores.clone(),
            levels: rows.levels.clone(),
            findings: rows.findings.clone(),
            other_rows: rows.detection.len() + rows.actions.len(),
        };
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("append");
        // Idempotent on run_id: a second append under the same run is ignored.
        if !inner.appended.iter().any(|a| a.run.run_id == run.run_id) {
            inner.appended.push(appended);
        }
        Ok(())
    }

    async fn commit(&self, run: &RunRef, c: &CommitInfo) -> Result<(), PortError> {
        let mut inner = self.inner.lock().unwrap();
        inner.ops.push("commit");
        if !inner.commits.contains_key(&run.run_id) {
            inner.commits.insert(run.run_id.clone(), c.clone());
            inner.committed_runs.push(run.clone());
        }
        Ok(())
    }
}
