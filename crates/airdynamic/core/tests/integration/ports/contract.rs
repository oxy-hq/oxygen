//! The port contract as functions over `Arc<dyn Port>`: the in-memory fakes run it here, and
//! plan 3 reruns the same functions against its Airhouse and Postgres adapters. Nothing here
//! names a fake; what a port alone cannot express (stalling a lease, reading back the check
//! summary) goes through [`LedgerProbe`], which each backend implements.

use oxy_airdynamic::batch::ActionBatch;
use oxy_airdynamic::batch::{
    DecisionBatch, DetectionBatch, FeatureId, ModelRef, ObservationBatch, PredictionBatch,
    RunStamp, ScoreBatch, SeriesKey, StateBatch, TargetId,
};
use oxy_airdynamic::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, ModelIdentity, ModelRegistry, RunLedger, ScoreJob,
    StampOutcome,
};
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, DecisionKey, ReadScope, RunKind, RunRef, StateQuery, Window,
};
use oxy_airdynamic::rows::{CheckSummary, FindingBatch, RunRows, ScoreLevels};
use oxy_airdynamic_wire::codes::{CensorKind, CheckCode, PredictionSource, WorldKind};
use std::collections::BTreeMap;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) mod reads;

/// What a ledger backend exposes to the contract beyond [`RunLedger`].
#[async_trait::async_trait]
pub(crate) trait LedgerProbe: Send + Sync {
    /// Every lease held now in workspace `ws` has expired: the holder stalled.
    async fn stall(&self, ws: Uuid);
    /// The check-summary rows recorded for `run`, sorted by (check, target, producer).
    async fn check_rows(&self, run: &RunRef) -> CheckSummary;
    /// The largest stamp [`RunLedger::stamp`] recorded for the job's (workspace, world,
    /// world_kind), advanced or not; `None` before the first. The engine never reads it: the
    /// stamp call itself applies the floor.
    async fn last_written_at(&self, job: &ScoreJob) -> Option<i64>;
}

/// The fakes' workspace. Each `contract_*` takes its own workspace id and derives every run id
/// from it, so a shared, non-empty backend can run the suite with a fresh id per call.
pub(crate) const WS: Uuid = Uuid::from_u128(0xA1);
pub(crate) const WORLD: &str = "contract_world";
const PRED: [u8; 16] = [7; 16];

pub(crate) fn stamp() -> RunStamp {
    RunStamp {
        revision: "rev-1".into(),
        module_build: "build-1".into(),
        kernel: Arc::from("test"),
        world_kind: WorldKind::Real,
    }
}

pub(crate) fn run_ref(ws: Uuid, run_id: &str, kind: RunKind) -> RunRef {
    RunRef {
        run_id: Arc::from(run_id),
        kind,
        workspace_id: ws,
        world: Arc::from(WORLD),
        stamp: stamp(),
        source: PredictionSource::Warehouse,
        written_at_us: 1,
    }
}

/// [`run_ref`] whose rows are written at `written_at_us` (the run's clock reading).
pub(crate) fn run_at(ws: Uuid, run_id: &str, written_at_us: i64) -> RunRef {
    RunRef {
        written_at_us,
        ..run_ref(ws, run_id, RunKind::Score)
    }
}

pub(crate) fn job(ws: Uuid) -> ScoreJob {
    ScoreJob {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        force_from: None,
    }
}

/// A scope over every step, for reads that only need the world.
pub(crate) fn scope_all(ws: Uuid) -> ReadScope {
    scope(ws, i64::MIN, i64::MAX)
}

fn scope(ws: Uuid, from: i64, to: i64) -> ReadScope {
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

fn series() -> SeriesKey {
    SeriesKey::new(WORLD, "units", "A")
}

fn one_obs(lo: f64, observed_at: i64) -> ObservationBatch {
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

fn one_prediction() -> PredictionBatch {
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

fn one_decision() -> DecisionBatch {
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

fn one_state() -> StateBatch {
    StateBatch {
        series: vec![series()],
        t: vec![4],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![9.0],
        available_at: vec![4],
    }
}

/// One score row for [`PRED`], scored against `obs_version` observed at `obs_observed_at`.
fn one_score(obs_version: [u8; 16], obs_observed_at: i64) -> ScoreBatch {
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
struct Owned {
    obs: ObservationBatch,
    state: StateBatch,
    decisions: DecisionBatch,
    predictions: Vec<PredictionBatch>,
    scores: Option<ScoreBatch>,
    levels: ScoreLevels,
    findings: FindingBatch,
    detection: DetectionBatch,
    actions: ActionBatch,
}

impl Owned {
    fn rows<'a>(&'a self, empty_scores: &'a ScoreBatch) -> RunRows<'a> {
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

async fn append(store: &dyn AirhouseStore, run: &RunRef, owned: &Owned) {
    let empty = ScoreBatch::empty(stamp());
    store.append(run, &owned.rows(&empty)).await.unwrap();
}

async fn commit(store: &dyn AirhouseStore, run: &RunRef, at: i64) {
    let info = CommitInfo {
        watermark: None,
        committed_at_us: at,
    };
    store.commit(run, &info).await.unwrap();
}

/// What every reader returns for the contract's one key of each kind.
struct Seen {
    obs_lo: Vec<f64>,
    predictions: usize,
    decisions: usize,
    state: usize,
    by_id: usize,
    by_key: usize,
    state_at: usize,
}

async fn seen(store: &dyn AirhouseStore, ws: Uuid) -> Seen {
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    let by_id = store.predictions_by_id(ws, WORLD, &[PRED]).await.unwrap();
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    let q = StateQuery {
        workspace_id: ws,
        world: Arc::from(WORLD),
        world_kind: WorldKind::Real,
        series: vec![series()],
        features: vec![FeatureId::from("on_hand")],
        as_of_us: vec![5],
    };
    let state_at = store.state_at(&q).await.unwrap();
    Seen {
        obs_lo: prior.observations.lo.clone(),
        predictions: prior.predictions.iter().map(PredictionBatch::len).sum(),
        decisions: prior.decisions.len(),
        state: prior.state.len(),
        by_id: by_id.iter().map(PredictionBatch::len).sum(),
        by_key: by_key.len(),
        state_at: state_at.len(),
    }
}

/// Rows appended without a `run_commits` marker are invisible to every reader, and a later
/// uncommitted version does not hide the committed one.
pub(crate) async fn contract_uncommitted_rows_are_invisible(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let run_a = run_ref(ws, &format!("run-a-{ws}"), RunKind::Score);
    let owned = Owned {
        obs: one_obs(15.0, 100),
        state: one_state(),
        decisions: one_decision(),
        predictions: vec![one_prediction()],
        ..Owned::default()
    };
    append(&*store, &run_a, &owned).await;
    let before = seen(&*store, ws).await;
    assert!(before.obs_lo.is_empty(), "uncommitted observation visible");
    assert_eq!(
        (before.predictions, before.decisions, before.state),
        (0, 0, 0)
    );
    assert_eq!((before.by_id, before.by_key, before.state_at), (0, 0, 0));

    commit(&*store, &run_a, 1_000).await;
    let after = seen(&*store, ws).await;
    assert_eq!(after.obs_lo, vec![15.0]);
    assert_eq!((after.predictions, after.decisions, after.state), (1, 1, 1));
    assert_eq!((after.by_id, after.by_key, after.state_at), (1, 1, 1));

    let run_b = run_ref(ws, &format!("run-b-{ws}"), RunKind::Score);
    let newer = Owned {
        obs: one_obs(30.0, 200),
        ..Owned::default()
    };
    append(&*store, &run_b, &newer).await;
    assert_eq!(
        seen(&*store, ws).await.obs_lo,
        vec![15.0],
        "uncommitted newer version won"
    );
}

/// `committed` returns, for every state key with `t` in the window, its newest version (one
/// row per key), whatever its `available_at` and whether or not its series has an observation
/// or a prediction: L1 dedupes state against it and keeps a key's first `available_at`.
pub(crate) async fn contract_committed_state_covers_window_keys(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let version = |value: f64| StateBatch {
        series: vec![SeriesKey::new(WORLD, "units", "lonely")],
        t: vec![12],
        feature: vec![FeatureId::from("on_hand")],
        value: vec![value],
        available_at: vec![5_000],
    };
    for (n, value, at) in [(1, 1.0, 10), (2, 2.0, 20)] {
        let run = run_at(ws, &format!("state-{n}-{ws}"), at);
        let owned = Owned {
            state: version(value),
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, at).await;
    }
    // The warehouse issue range is empty: only the window rule can return the key.
    let prior = store.committed(&scope(ws, 10, 20)).await.unwrap();
    let s = &prior.state;
    let rows: Vec<(f64, i64)> = (0..s.len())
        .filter(|&i| s.t[i] == 12 && s.feature[i] == FeatureId::from("on_hand"))
        .map(|i| (s.value[i], s.available_at[i]))
        .collect();
    assert_eq!(
        rows,
        vec![(2.0, 5_000)],
        "one row per key, the newest version"
    );
}

/// Observations of (`target`, A, `t`) as one batch, each `(lo, kind, observed_at)` row.
fn versions(target: &str, t: i64, rows: &[(f64, CensorKind, i64)]) -> ObservationBatch {
    let mut b = ObservationBatch::default();
    for &(lo, kind, at) in rows {
        let hi = if kind == CensorKind::Unsettled {
            f64::INFINITY
        } else {
            lo
        };
        b.series.push(SeriesKey::new(WORLD, target, "A"));
        b.target.push(TargetId::from(target));
        b.t.push(t);
        b.lo.push(lo);
        b.hi.push(hi);
        b.kind.push(kind);
        b.obs_version
            .push(oxy_airdynamic_wire::ids::obs_version(lo, hi, kind));
        b.observed_at.push(at);
    }
    b
}

fn extend_obs(dst: &mut ObservationBatch, src: ObservationBatch) {
    dst.series.extend(src.series);
    dst.target.extend(src.target);
    dst.t.extend(src.t);
    dst.lo.extend(src.lo);
    dst.hi.extend(src.hi);
    dst.kind.extend(src.kind);
    dst.obs_version.extend(src.obs_version);
    dst.observed_at.extend(src.observed_at);
}

/// One row per key of `b`, by (target, t): (lo, observed_at). Fails on a second row for a key,
/// so the map hides no row.
fn by_key(b: &ObservationBatch) -> BTreeMap<(String, i64), (f64, i64)> {
    let mut out = BTreeMap::new();
    for i in 0..b.len() {
        let key = (b.target[i].0.to_string(), b.t[i]);
        let prev = out.insert(key.clone(), (b.lo[i], b.observed_at[i]));
        assert!(prev.is_none(), "two rows for {key:?}");
    }
    out
}

fn rows(want: &[(&str, i64, f64, i64)]) -> BTreeMap<(String, i64), (f64, i64)> {
    want.iter()
        .map(|w| ((w.0.to_string(), w.1), (w.2, w.3)))
        .collect()
}

/// `committed` reads every key once, at its newest version, in `observations`, and each key of
/// a `first_seen` target that has a settled version once more, at its earliest settled version,
/// in `first_settled` (Task 8's carry, ruling 11; the roles are separate fields, Task 11 review
/// ruling): L1 dedupes against the newest, scoring scores the first settled. Two versions
/// observed at one time are ordered by the runs' `written_at` (`asks` t = 13: the later stamp,
/// with the smaller run id, is the newest; the earlier one is the first settled).
pub(crate) async fn contract_first_seen_reads_first_settled_version(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let (u, e) = (CensorKind::Unsettled, CensorKind::Exact);
    let history = [(3.0, u, 100), (10.0, e, 200), (12.0, e, 300)];
    for (n, &row) in history.iter().enumerate() {
        let run = run_at(ws, &format!("fs-{n}-{ws}"), row.2);
        let mut obs = versions("asks", 10, &[row]);
        for (target, t, kept) in [("units", 10, row), ("asks", 11, (row.0, u, row.2))] {
            extend_obs(&mut obs, versions(target, t, &[kept]));
        }
        if n == 0 {
            extend_obs(&mut obs, versions("asks", 12, &[(7.0, e, 100)]));
        }
        let owned = Owned {
            obs,
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, row.2).await;
    }
    // A same-time restatement: one `observed_at`, the later stamp under the smaller run id.
    for (run_id, at, v) in [("fs-z", 400, 5.0), ("fs-a", 401, 6.0)] {
        let run = run_at(ws, &format!("{run_id}-{ws}"), at);
        let owned = Owned {
            obs: versions("asks", 13, &[(v, e, 400)]),
            ..Owned::default()
        };
        append(&*store, &run, &owned).await;
        commit(&*store, &run, at).await;
    }
    let scope = ReadScope {
        first_seen: vec![TargetId::from("asks")],
        ..scope(ws, 0, 20)
    };
    let prior = store.committed(&scope).await.unwrap();
    let newest = [
        ("asks", 10, 12.0, 300),
        ("asks", 11, 12.0, 300),
        ("asks", 12, 7.0, 100),
        ("asks", 13, 6.0, 400),
        ("units", 10, 12.0, 300),
    ];
    assert_eq!(by_key(&prior.observations), rows(&newest), "newest");
    let first = [
        ("asks", 10, 10.0, 200),
        ("asks", 12, 7.0, 100),
        ("asks", 13, 5.0, 400),
    ];
    assert_eq!(by_key(&prior.first_settled), rows(&first), "first settled");
}

/// Appends and commits one score of [`PRED`] in run `name`, written at `written_at_us`.
async fn score_run(store: &dyn AirhouseStore, run: RunRef, version: [u8; 16], obs_at: i64) {
    let owned = Owned {
        scores: Some(one_score(version, obs_at)),
        ..Owned::default()
    };
    append(store, &run, &owned).await;
    commit(store, &run, run.written_at_us).await;
}

async fn winner(store: &dyn AirhouseStore, ws: Uuid) -> Option<[u8; 16]> {
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    prior.scored.get(&PRED).map(|v| v.obs_version)
}

/// Scores dedupe by `obs_observed_at`, then `scored_at` (the run's `written_at_us`), then
/// `run_id`, newest first (design §10.2, §12.6 "fresh reads"). A run that scores an older
/// observation loses even when it wrote later with the larger `run_id`; on equal observations
/// the later write wins even with the smaller `run_id`.
pub(crate) async fn contract_score_dedupe_orders_by_observation_first(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let s = &*store;
    score_run(s, run_at(ws, &format!("run-1-{ws}"), 1_000), [2; 16], 200).await;
    score_run(s, run_at(ws, &format!("run-2-{ws}"), 2_000), [1; 16], 100).await;
    assert_eq!(winner(s, ws).await, Some([2; 16]), "stale score won");

    score_run(s, run_at(ws, &format!("run-3-{ws}"), 3_000), [3; 16], 300).await;
    assert_eq!(winner(s, ws).await, Some([3; 16]), "newer observation lost");

    // Equal `obs_observed_at`: `scored_at` decides before `run_id` does.
    score_run(s, run_at(ws, &format!("run-z-{ws}"), 4_000), [4; 16], 400).await;
    score_run(s, run_at(ws, &format!("run-a-{ws}"), 5_000), [5; 16], 400).await;
    assert_eq!(winner(s, ws).await, Some([5; 16]), "run_id beat scored_at");
}

/// One run's version of the contract's observation, state, decision and prediction keys, all
/// at the same `observed_at`/`recorded_at` as the other run's; `v` tells the versions apart.
fn tied_versions(v: f64) -> Owned {
    let mut state = one_state();
    state.value = vec![v];
    let mut decisions = one_decision();
    decisions.taken = vec![v];
    let mut prediction = one_prediction();
    prediction.q = vec![v];
    Owned {
        obs: one_obs(v, 100),
        state,
        decisions,
        predictions: vec![prediction],
        ..Owned::default()
    }
}

/// Every newest-version rule (observations, state, predictions; the decision versions' order)
/// breaks an `observed_at`/`available_at`/`recorded_at` tie on the run's stamped `written_at`,
/// which increases strictly per world, before `run_id` (F1 ruling). Here the later stamp has
/// the smaller `run_id`.
pub(crate) async fn contract_newest_version_ties_break_on_written_at(
    store: Arc<dyn AirhouseStore>,
    ws: Uuid,
) {
    let s = &*store;
    for (run_id, at, v) in [("run-z", 1_000, 15.0), ("run-a", 2_000, 30.0)] {
        let run = run_at(ws, &format!("{run_id}-{ws}"), at);
        append(s, &run, &tied_versions(v)).await;
        commit(s, &run, at).await;
    }
    let prior = s.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(prior.observations.lo, vec![30.0], "observation");
    assert_eq!(prior.state.value, vec![30.0], "state");
    let q: Vec<f64> = prior.predictions.iter().flat_map(|p| p.q.clone()).collect();
    assert_eq!(q, vec![30.0], "prediction");
    assert_eq!(
        prior.decisions.taken,
        vec![15.0, 30.0],
        "decision versions, oldest first"
    );
    let by_id = s.predictions_by_id(ws, WORLD, &[PRED]).await.unwrap();
    let q: Vec<f64> = by_id.iter().flat_map(|p| p.q.clone()).collect();
    assert_eq!(q, vec![30.0], "prediction by id");
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = s
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(
        by_key.taken,
        vec![15.0, 30.0],
        "decisions by key, oldest first"
    );
}

/// Committing a run twice adds no second marker: its rows are seen once by every reader.
pub(crate) async fn contract_commit_is_idempotent(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let run = run_ref(ws, &format!("run-c-{ws}"), RunKind::Ingest);
    let owned = Owned {
        decisions: one_decision(),
        ..Owned::default()
    };
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 1_000).await;
    commit(&*store, &run, 2_000).await;
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(by_key.len(), 1, "decisions_by_key after a second commit");
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(
        prior.decisions.len(),
        1,
        "committed().decisions after a second commit"
    );
}

/// A second append under a run id that already appended is ignored: committing the run
/// makes each of its rows visible once.
pub(crate) async fn contract_append_is_idempotent_per_run(store: Arc<dyn AirhouseStore>, ws: Uuid) {
    let run = run_ref(ws, &format!("run-a2-{ws}"), RunKind::Ingest);
    let owned = Owned {
        decisions: one_decision(),
        ..Owned::default()
    };
    append(&*store, &run, &owned).await;
    append(&*store, &run, &owned).await;
    commit(&*store, &run, 1_000).await;
    let key = DecisionKey {
        series: series(),
        t: 10,
        action: FeatureId::from("order"),
    };
    let by_key = store
        .decisions_by_key(ws, WORLD, WorldKind::Real, &[key])
        .await
        .unwrap();
    assert_eq!(by_key.len(), 1, "decisions_by_key after a second append");
    let prior = store.committed(&scope(ws, 0, 20)).await.unwrap();
    assert_eq!(
        prior.decisions.len(),
        1,
        "committed().decisions after a second append"
    );
}

async fn claimed(ledger: &dyn RunLedger, ws: Uuid) -> Claim {
    match ledger.claim(&job(ws)).await.unwrap() {
        ClaimOutcome::Claimed(c) => c,
        ClaimOutcome::Busy { retry_after_us } => panic!("busy for {retry_after_us}us"),
    }
}

async fn advance(ledger: &dyn RunLedger, ws: Uuid, claim: &Claim, wm: i64) -> AdvanceOutcome {
    ledger.advance(&job(ws), claim, wm).await.unwrap()
}

async fn stamp_at(ledger: &dyn RunLedger, ws: Uuid, claim: &Claim, now_us: i64) -> StampOutcome {
    ledger.stamp(&job(ws), claim, now_us).await.unwrap()
}

/// A stamp is strictly greater than every earlier stamp of the world, whether or not its run
/// advanced: a run that stamps (and commits its rows) but never advances, because its lease
/// expired, still raises the floor for the next run at an equal or slower clock. A claim that
/// lost its lease stamps nothing.
pub(crate) async fn contract_unadvanced_stamp_raises_the_floor(
    ledger: Arc<dyn RunLedger>,
    probe: &dyn LedgerProbe,
    ws: Uuid,
) {
    let l = &*ledger;
    assert_eq!(probe.last_written_at(&job(ws)).await, None);
    let first = claimed(l, ws).await;
    assert_eq!(
        stamp_at(l, ws, &first, 500).await,
        StampOutcome::Stamped(500)
    );
    // `first` commits its rows at 500, then stalls before `advance`.
    probe.stall(ws).await;
    let second = claimed(l, ws).await;
    assert_eq!(stamp_at(l, ws, &first, 900).await, StampOutcome::LeaseLost);
    assert_eq!(
        stamp_at(l, ws, &second, 500).await,
        StampOutcome::Stamped(501),
        "an equal clock reading"
    );
    assert_eq!(advance(l, ws, &second, 1).await, AdvanceOutcome::Advanced);
    let third = claimed(l, ws).await;
    assert_eq!(
        stamp_at(l, ws, &third, 300).await,
        StampOutcome::Stamped(502),
        "a slower clock"
    );
    assert_eq!(probe.last_written_at(&job(ws)).await, Some(502));
    assert_eq!(advance(l, ws, &third, 1).await, AdvanceOutcome::Advanced);
}

/// A held lease makes a second claim `Busy`. Once the holder stalls past its lease, a new
/// claim wins, and the stalled run's `advance` is `LeaseLost` and moves nothing.
pub(crate) async fn contract_stalled_run_cannot_advance(
    ledger: Arc<dyn RunLedger>,
    probe: &dyn LedgerProbe,
    ws: Uuid,
) {
    let l = &*ledger;
    let first = claimed(l, ws).await;
    assert_eq!(first.watermark, None);
    match l.claim(&job(ws)).await.unwrap() {
        ClaimOutcome::Busy { retry_after_us } => assert!(retry_after_us > 0),
        ClaimOutcome::Claimed(c) => panic!("a held lease was claimed again: {}", c.run_id),
    }
    probe.stall(ws).await;
    let second = claimed(l, ws).await;
    assert_ne!(first.run_id, second.run_id);
    assert_eq!(advance(l, ws, &first, 500).await, AdvanceOutcome::LeaseLost);
    assert_eq!(advance(l, ws, &second, 100).await, AdvanceOutcome::Advanced);
    let last = claimed(l, ws).await;
    assert_eq!(last.watermark, Some(100));
    assert_eq!(advance(l, ws, &last, 100).await, AdvanceOutcome::Advanced);
}

/// A claim against a held lease is `Busy`, with time left on it, and changes nothing: the holder
/// still stamps and advances. Once the lease expires, the next claim gets a fresh run id and
/// the stored watermark, and the expired holder can neither stamp nor advance.
pub(crate) async fn contract_claim_is_busy_until_the_lease_expires(
    ledger: Arc<dyn RunLedger>,
    probe: &dyn LedgerProbe,
    ws: Uuid,
) {
    let l = &*ledger;
    let first = claimed(l, ws).await;
    let busy = |o: ClaimOutcome| match o {
        ClaimOutcome::Busy { retry_after_us } => retry_after_us > 0,
        ClaimOutcome::Claimed(c) => panic!("a held lease was claimed again: {}", c.run_id),
    };
    assert!(busy(l.claim(&job(ws)).await.unwrap()), "retry_after_us > 0");
    assert!(matches!(
        stamp_at(l, ws, &first, 100).await,
        StampOutcome::Stamped(_)
    ));
    assert_eq!(advance(l, ws, &first, 7).await, AdvanceOutcome::Advanced);

    let held = claimed(l, ws).await;
    assert!(busy(l.claim(&job(ws)).await.unwrap()));
    probe.stall(ws).await;
    let next = claimed(l, ws).await;
    assert_ne!(next.run_id, held.run_id, "a fresh run id");
    assert_ne!(next.run_id, first.run_id);
    assert_eq!(next.watermark, Some(7));
    assert_eq!(stamp_at(l, ws, &held, 200).await, StampOutcome::LeaseLost);
    assert_eq!(advance(l, ws, &held, 9).await, AdvanceOutcome::LeaseLost);
    assert_eq!(advance(l, ws, &next, 7).await, AdvanceOutcome::Advanced);
}

/// An expired lease cannot advance even when nobody has claimed it since.
pub(crate) async fn contract_expired_lease_cannot_advance(
    ledger: Arc<dyn RunLedger>,
    probe: &dyn LedgerProbe,
    ws: Uuid,
) {
    let l = &*ledger;
    let first = claimed(l, ws).await;
    probe.stall(ws).await;
    assert_eq!(advance(l, ws, &first, 100).await, AdvanceOutcome::LeaseLost);
    let next = claimed(l, ws).await;
    assert_eq!(next.watermark, None, "an expired lease moved the watermark");
    assert_eq!(advance(l, ws, &next, 0).await, AdvanceOutcome::Advanced);
}

/// `advance` releases the lease, and a lower watermark leaves the stored one where it is.
pub(crate) async fn contract_advance_never_moves_backward(ledger: Arc<dyn RunLedger>, ws: Uuid) {
    let l = &*ledger;
    let first = claimed(l, ws).await;
    assert_eq!(advance(l, ws, &first, 100).await, AdvanceOutcome::Advanced);
    let second = claimed(l, ws).await;
    assert_eq!(second.watermark, Some(100));
    assert_eq!(advance(l, ws, &second, 50).await, AdvanceOutcome::Advanced);
    let last = claimed(l, ws).await;
    assert_eq!(last.watermark, Some(100));
    assert_eq!(advance(l, ws, &last, 100).await, AdvanceOutcome::Advanced);
}

fn summary() -> CheckSummary {
    CheckSummary {
        check: vec![CheckCode::Closed, CheckCode::LowCoverage],
        target: vec![Some(TargetId::from("units")), Some(TargetId::from("units"))],
        producer: vec![None, Some(Arc::from("pusher"))],
        count: vec![1, 1],
    }
}

/// Recording one run's summary twice leaves one row per key, for score and ingest runs alike.
pub(crate) async fn contract_check_summary_is_idempotent(
    ledger: Arc<dyn RunLedger>,
    probe: &dyn LedgerProbe,
    ws: Uuid,
) {
    let score = run_ref(ws, &format!("run-s-{ws}"), RunKind::Score);
    ledger.record_checks(&score, &summary()).await.unwrap();
    ledger.record_checks(&score, &summary()).await.unwrap();
    assert_eq!(probe.check_rows(&score).await, summary());

    let ingest = run_ref(ws, &format!("ingest-1-{ws}"), RunKind::Ingest);
    assert_eq!(probe.check_rows(&ingest).await, CheckSummary::default());
    ledger.record_checks(&ingest, &summary()).await.unwrap();
    assert_eq!(probe.check_rows(&ingest).await, summary());
    assert_eq!(probe.check_rows(&score).await, summary());
}

fn identity(producer: &str, version: &str) -> ModelIdentity {
    ModelIdentity {
        world: Arc::from(WORLD),
        producer: Arc::from(producer),
        model_version: Arc::from(version),
        config_hash: Arc::from(""),
    }
}

/// The same identity gets the same id within a call and across calls; distinct identities
/// get distinct ids. No id value is assumed.
pub(crate) async fn contract_registry_ids_are_stable(reg: Arc<dyn ModelRegistry>, ws: Uuid) {
    let (a, b, c) = (
        identity("a", "v1"),
        identity("b", "v1"),
        identity("a", "v2"),
    );
    let first = reg
        .upsert(ws, &[a.clone(), b.clone(), a.clone()])
        .await
        .unwrap();
    assert_eq!(first.len(), 3);
    assert_eq!(first[0], first[2], "same identity, one call");
    assert_ne!(first[0], first[1], "distinct identities");
    let again = reg.upsert(ws, &[b, c, a]).await.unwrap();
    assert_eq!(again[0], first[1], "same identity, across calls");
    assert_eq!(again[2], first[0], "same identity, across calls");
    assert!(!first.contains(&again[1]), "a new identity reused an id");
}
