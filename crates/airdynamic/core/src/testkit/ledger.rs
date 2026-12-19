//! The ledger and registry contract: leases, the watermark, stamps and check summaries.

use super::fixtures::{WORLD, job, run_ref};
use crate::batch::TargetId;
use crate::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, ModelIdentity, ModelRegistry, RunLedger, ScoreJob,
    StampOutcome,
};
use crate::ports::store::{RunKind, RunRef};
use crate::rows::CheckSummary;
use oxy_airdynamic_wire::codes::CheckCode;
use std::sync::Arc;
use uuid::Uuid;

/// What a ledger backend exposes to the contract beyond [`RunLedger`].
#[async_trait::async_trait]
pub trait LedgerProbe: Send + Sync {
    /// Every lease held now in workspace `ws` has expired: the holder stalled.
    async fn stall(&self, ws: Uuid);
    /// The check-summary rows recorded for `run`, sorted by (check, target, producer).
    async fn check_rows(&self, run: &RunRef) -> CheckSummary;
    /// The largest stamp [`RunLedger::stamp`] recorded for the job's (workspace, world,
    /// world_kind), advanced or not; `None` before the first. The engine never reads it: the
    /// stamp call itself applies the floor.
    async fn last_written_at(&self, job: &ScoreJob) -> Option<i64>;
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
pub async fn contract_unadvanced_stamp_raises_the_floor(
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
pub async fn contract_stalled_run_cannot_advance(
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
pub async fn contract_claim_is_busy_until_the_lease_expires(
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
pub async fn contract_expired_lease_cannot_advance(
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
pub async fn contract_advance_never_moves_backward(ledger: Arc<dyn RunLedger>, ws: Uuid) {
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
pub async fn contract_check_summary_is_idempotent(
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
pub async fn contract_registry_ids_are_stable(reg: Arc<dyn ModelRegistry>, ws: Uuid) {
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
