//! The run ledger: a watermark row per (workspace, world, world_kind) with a single-flight
//! lease, and the per-run check summaries.

use super::FakeClock;
use oxy_airdynamic::batch::TargetId;
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::control::{
    AdvanceOutcome, Claim, ClaimOutcome, Clock, ModuleBuild, RunLedger, ScoreJob, StampOutcome,
};
use oxy_airdynamic::ports::store::RunRef;
use oxy_airdynamic::rows::CheckSummary;
use oxy_airdynamic_wire::codes::CheckCode;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

type RowKey = (Uuid, Arc<str>, u8);
type CheckKey = (RowKey, Arc<str>, u8, Option<TargetId>, Option<Arc<str>>);

#[derive(Default)]
struct Row {
    watermark: Option<i64>,
    written_at: Option<i64>,
    /// (holder run id, lease until, UTC micros).
    lease: Option<(Arc<str>, i64)>,
}

#[derive(Default)]
struct Inner {
    claims: u32,
    rows: BTreeMap<RowKey, Row>,
    checks: BTreeMap<CheckKey, u64>,
}

/// Run ids count successful claims from `run-0001` (a `Busy` mints none), or down from
/// `run-9999` after [`FakeLedger::descending_run_ids`]. Every claim names the same revision and build. A lease
/// lasts `lease_us` on the shared [`FakeClock`]; [`FakeLedger::expire`] ends the held ones now.
pub(crate) struct FakeLedger {
    clock: Arc<FakeClock>,
    revision: Arc<str>,
    build: Option<ModuleBuild>,
    lease_us: i64,
    descending: bool,
    inner: Mutex<Inner>,
}

fn row_key(job: &ScoreJob) -> RowKey {
    (job.workspace_id, job.world.clone(), job.world_kind as u8)
}

impl FakeLedger {
    pub(crate) fn new(clock: Arc<FakeClock>, revision: &str, build: Option<ModuleBuild>) -> Self {
        Self {
            clock,
            revision: Arc::from(revision),
            build,
            lease_us: 60_000_000,
            descending: false,
            inner: Mutex::new(Inner::default()),
        }
    }

    /// Run ids count down, so a later run's id sorts first: a real ledger's ids carry no order.
    pub(crate) fn descending_run_ids(mut self) -> Self {
        self.descending = true;
        self
    }

    /// Every held lease expires now, as if its holder stalled.
    pub(crate) fn expire(&self) {
        let now = self.clock.now_us();
        for row in self.inner.lock().unwrap().rows.values_mut() {
            if let Some((_, until)) = row.lease.as_mut() {
                *until = now;
            }
        }
    }

    /// The largest stamp recorded for `job`'s row, advanced or not.
    pub(crate) fn last_written_at(&self, job: &ScoreJob) -> Option<i64> {
        let inner = self.inner.lock().unwrap();
        inner.rows.get(&row_key(job)).and_then(|r| r.written_at)
    }

    /// The summary rows recorded for `run`, sorted by (check, target, producer).
    pub(crate) fn check_rows(&self, run: &RunRef) -> CheckSummary {
        let key: RowKey = (
            run.workspace_id,
            run.world.clone(),
            run.stamp.world_kind as u8,
        );
        let mut out = CheckSummary::default();
        let inner = self.inner.lock().unwrap();
        let rows = inner
            .checks
            .iter()
            .filter(|((k, id, ..), _)| *k == key && *id == run.run_id);
        for ((_, _, check, target, producer), count) in rows {
            out.check.push(CheckCode::try_from(*check).unwrap());
            out.target.push(target.clone());
            out.producer.push(producer.clone());
            out.count.push(*count);
        }
        out
    }
}

#[async_trait::async_trait]
impl RunLedger for FakeLedger {
    async fn claim(&self, job: &ScoreJob) -> Result<ClaimOutcome, PortError> {
        let now = self.clock.now_us();
        let mut inner = self.inner.lock().unwrap();
        let held = inner.rows.get(&row_key(job)).and_then(|r| r.lease.as_ref());
        if let Some((_, until)) = held
            && *until > now
        {
            return Ok(ClaimOutcome::Busy {
                retry_after_us: until - now,
            });
        }
        inner.claims += 1;
        let n = if self.descending {
            10_000 - inner.claims
        } else {
            inner.claims
        };
        let run_id: Arc<str> = Arc::from(format!("run-{n:04}"));
        let row = inner.rows.entry(row_key(job)).or_default();
        let lease_until_us = now + self.lease_us;
        row.lease = Some((run_id.clone(), lease_until_us));
        Ok(ClaimOutcome::Claimed(Claim {
            run_id,
            revision: self.revision.clone(),
            build: self.build.clone(),
            watermark: row.watermark,
            lease_until_us,
        }))
    }

    async fn advance(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        watermark: i64,
    ) -> Result<AdvanceOutcome, PortError> {
        let now = self.clock.now_us();
        let mut inner = self.inner.lock().unwrap();
        let row = inner.rows.entry(row_key(job)).or_default();
        let holds = matches!(&row.lease, Some((id, until)) if *id == claim.run_id && *until > now);
        if !holds {
            return Ok(AdvanceOutcome::LeaseLost);
        }
        row.watermark = Some(row.watermark.map_or(watermark, |w| w.max(watermark)));
        row.lease = None;
        Ok(AdvanceOutcome::Advanced)
    }

    async fn stamp(
        &self,
        job: &ScoreJob,
        claim: &Claim,
        now_us: i64,
    ) -> Result<StampOutcome, PortError> {
        let now = self.clock.now_us();
        let mut inner = self.inner.lock().unwrap();
        let row = inner.rows.entry(row_key(job)).or_default();
        let holds = matches!(&row.lease, Some((id, until)) if *id == claim.run_id && *until > now);
        if !holds {
            return Ok(StampOutcome::LeaseLost);
        }
        let at = row
            .written_at
            .map_or(now_us, |last| now_us.max(last.saturating_add(1)));
        row.written_at = Some(at);
        Ok(StampOutcome::Stamped(at))
    }

    async fn record_checks(&self, run: &RunRef, s: &CheckSummary) -> Result<(), PortError> {
        let key: RowKey = (
            run.workspace_id,
            run.world.clone(),
            run.stamp.world_kind as u8,
        );
        let mut inner = self.inner.lock().unwrap();
        for i in 0..s.check.len() {
            let k = (
                key.clone(),
                run.run_id.clone(),
                s.check[i] as u8,
                s.target[i].clone(),
                s.producer[i].clone(),
            );
            inner.checks.insert(k, s.count[i]);
        }
        Ok(())
    }
}
