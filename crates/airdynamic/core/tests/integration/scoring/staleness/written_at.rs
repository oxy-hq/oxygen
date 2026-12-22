//! Score runs write at strictly increasing `written_at_us` per world, so a retraction and a
//! restore win the store's dedupe even when the clock does not move.

use super::*;
use crate::fakes::{FakeClock, FakeLedger, FakeStore};
use oxy_airdynamic::ports::control::{
    AdvanceOutcome, ClaimOutcome, ModuleBuild, RunLedger, ScoreJob, StampOutcome, score_written_at,
};
use oxy_airdynamic::ports::store::{AirhouseStore, CommitInfo, RunKind, RunRef};
use oxy_airdynamic::rows::{FindingBatch, RunRows};
use oxy_airdynamic_wire::codes::PredictionSource;
use uuid::Uuid;

const WS: Uuid = Uuid::from_u128(7);

fn job() -> ScoreJob {
    ScoreJob {
        workspace_id: WS,
        world: Arc::from("toy"),
        world_kind: WorldKind::Real,
        force_from: None,
    }
}

/// Claims, stamps the run with [`score_written_at`], appends `out`'s scores and levels, commits
/// and advances, as `run_world` will.
async fn commit_run(ledger: &FakeLedger, clock: &FakeClock, store: &FakeStore, out: &L3Out) {
    let ClaimOutcome::Claimed(claim) = ledger.claim(&job()).await.unwrap() else {
        panic!("busy");
    };
    let StampOutcome::Stamped(written_at_us) = score_written_at(ledger, clock, &job(), &claim)
        .await
        .unwrap()
    else {
        panic!("lease lost");
    };
    let run = RunRef {
        run_id: claim.run_id.clone(),
        kind: RunKind::Score,
        workspace_id: WS,
        world: Arc::from("toy"),
        stamp: stamp(),
        source: PredictionSource::Warehouse,
        written_at_us,
        grain: None,
    };
    let (obs, state, dec) = Default::default();
    let (det, act, empty) = (
        Default::default(),
        Default::default(),
        FindingBatch::default(),
    );
    let rows = RunRows {
        observations: &obs,
        state: &state,
        decisions: &dec,
        predictions: &[],
        scores: &out.scores,
        levels: &out.levels,
        findings: &empty,
        detection: &det,
        actions: &act,
    };
    store.append(&run, &rows).await.unwrap();
    let info = CommitInfo {
        watermark: None,
        committed_at_us: written_at_us,
    };
    store.commit(&run, &info).await.unwrap();
    let advanced = ledger.advance(&job(), &claim, 0).await;
    assert_eq!(advanced.unwrap(), AdvanceOutcome::Advanced);
}

/// Three runs at one frozen clock reading, with run ids that sort against run order: the
/// retraction (run 2) and the restore (run 3) tie the score they supersede on
/// `obs_observed_at`, and still win through the store's dedupe.
#[tokio::test]
async fn retraction_and_restore_win_at_a_frozen_clock() {
    let clock = Arc::new(FakeClock::at(5_000));
    let build = ModuleBuild {
        store_key: None,
        id: Arc::from("build-1"),
        schema_hash: [0; 16],
    };
    let ledger = FakeLedger::new(clock.clone(), "rev-1", Some(build)).descending_run_ids();
    let store = FakeStore::new();
    let id = pid("pusher", "size", "A", 101);
    let [first, second, third] = flip_runs();
    let kinds = [CensorKind::Exact, CensorKind::Closed, CensorKind::Exact];
    for (out, kind) in [first, second, third].iter().zip(kinds) {
        commit_run(&ledger, &clock, &store, out).await;
        let shown = store.scored(WS, "toy");
        assert_eq!(shown[&id].0, kind, "the latest run's row wins");
    }
    let times: Vec<i64> = store
        .committed_runs()
        .iter()
        .map(|r| r.written_at_us)
        .collect();
    assert_eq!(
        times,
        vec![5_000, 5_001, 5_002],
        "strictly increasing per world"
    );
}
