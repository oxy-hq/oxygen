//! The engine's [`RunHooks`] over the run's row: stop on cancel or wall time, and checkpoint
//! every finished scoring batch in `decision_run_scenario_metrics` (ruling R-a4).
//!
//! The engine runs on a blocking thread and the store is async, so every load and save goes
//! through `Handle::block_on`. A failed load is a miss (the batch is recomputed); a failed
//! save fails the run (`DecisionError::Hook`), since a run that cannot checkpoint cannot keep
//! its promise that a finished batch is never recomputed.
//!
//! Only scoring batches reach `load` / `save`; a run that keeps detail recomputes its batches
//! on resume (ruling R9, `oxy_decision::hooks`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use oxy_decision::{BatchKey, BatchTotals, RunHooks, Stop};
use sea_orm::DatabaseConnection;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::store;

/// How long a module call may run past a stop before its isolate is terminated: the engine
/// stops at the next step boundary, and only a call that never returns needs the hammer.
pub const TERMINATE_GRACE: Duration = Duration::from_secs(5);

/// How long the work before the engine's first stop check (the loaders, the stored batches'
/// loads, the `sampler`) may run when the run is already past its deadline, so a late
/// re-claim keeps what was stored while a hung loader is still cut (review I1).
pub const LOADER_ALLOWANCE: Duration = Duration::from_secs(300);

/// A simulated crash, for tests (ruling R6): after this many saved batches the run stops with
/// no terminal write, leaving its row `running` and claimable.
#[derive(Clone, Debug, Default)]
pub struct Fault {
    pub crash_after_saves: Option<usize>,
    pub crashed: Arc<AtomicBool>,
}

impl Fault {
    pub fn crashed(&self) -> bool {
        self.crashed.load(Ordering::SeqCst)
    }
}

pub struct DbHooks {
    pub db: DatabaseConnection,
    pub run_id: Uuid,
    pub handle: Handle,
    pub cancel: CancellationToken,
    pub deadline: Instant,
    /// Scoring batches finished so far (loaded or run), as `batches_done`.
    pub batches_done: i32,
    pub batches_planned: Option<i32>,
    /// Batches this attempt loaded rather than ran: an earlier attempt drew their inputs.
    pub loaded: usize,
    pub saves: usize,
    pub fault: Fault,
    /// Told at every stop check: the watchdog's deadline arm waits for the first ([`Arming`]).
    pub engine_started: Arc<Notify>,
}

impl DbHooks {
    fn progress(&mut self) {
        self.batches_done += 1;
        let progress = store::record_progress(
            &self.db,
            self.run_id,
            self.batches_done,
            self.batches_planned,
        );
        if let Err(e) = self.handle.block_on(progress) {
            tracing::warn!(run_id = %self.run_id, error = %e, "decision run: progress not recorded");
        }
    }
}

/// Why a run should stop now, if it should: a cancel first (an explicit ask wins), then the
/// deadline.
pub fn stop_reason(cancelled: bool, deadline: Instant, now: Instant) -> Option<Stop> {
    match (cancelled, now >= deadline) {
        (true, _) => Some(Stop::Cancelled),
        (false, true) => Some(Stop::WallTime),
        (false, false) => None,
    }
}

impl RunHooks for DbHooks {
    fn stop(&self) -> Option<Stop> {
        // Stores a permit when nobody waits yet: the watchdog consumes it once.
        self.engine_started.notify_one();
        if self.fault.crashed() {
            return Some(Stop::Cancelled);
        }
        stop_reason(self.cancel.is_cancelled(), self.deadline, Instant::now())
    }

    fn load(&mut self, key: &BatchKey) -> Option<BatchTotals> {
        let found = self
            .handle
            .block_on(store::load_batch(&self.db, self.run_id, key));
        match found {
            Ok(Some(totals)) => {
                self.loaded += 1;
                self.progress();
                Some(totals)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(run_id = %self.run_id, error = %e, "decision run: batch lookup failed; recomputing it");
                None
            }
        }
    }

    fn save(&mut self, _key: &BatchKey, totals: &BatchTotals) -> Result<(), String> {
        let saved = store::save_batch(&self.db, self.run_id, totals);
        if let Err(e) = self.handle.block_on(saved) {
            // Logged here, under the run's id: the run stores only that the save failed.
            tracing::error!(run_id = %self.run_id, error = %e, "decision run: saving a finished batch failed");
            return Err(e.to_string());
        }
        self.saves += 1;
        self.progress();
        if self.fault.crash_after_saves == Some(self.saves) {
            self.fault.crashed.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// When the watchdog's deadline arm fires (review I1).
pub struct Arming {
    pub deadline: Instant,
    /// Until the engine's first stop check, the arm fires at `max(deadline, this)`.
    pub before_engine: Instant,
    /// Told at the engine's stop checks ([`DbHooks::engine_started`]).
    pub engine_started: Arc<Notify>,
}

/// Terminate the isolate if a stop is not honoured within [`TERMINATE_GRACE`]: a cancel plus
/// the grace, or the deadline plus the grace. The deadline arm waits for the engine's first
/// stop check, which follows the loaders and every stored batch's load: from then on the
/// engine asks before every module call, so a run already past its deadline makes none, and
/// its stored batches are summarized rather than lost to a module stopped mid-loader. Before
/// that check it fires at `max(deadline, before_engine)`. Aborted when the run ends.
pub fn spawn_watchdog(
    arming: Arming,
    cancel: CancellationToken,
    terminate: Arc<dyn Fn() + Send + Sync>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let graced = |at: Instant| tokio::time::Instant::from_std(at) + TERMINATE_GRACE;
        let before_engine = graced(arming.deadline.max(arming.before_engine));
        let at_deadline = tokio::select! {
            _ = tokio::time::sleep_until(before_engine) => None,
            _ = arming.engine_started.notified() => Some(graced(arming.deadline)),
            _ = cancel.cancelled() => {
                tokio::time::sleep(TERMINATE_GRACE).await;
                None
            }
        };
        if let Some(at) = at_deadline {
            tokio::select! {
                _ = tokio::time::sleep_until(at) => {}
                _ = cancel.cancelled() => tokio::time::sleep(TERMINATE_GRACE).await,
            }
        }
        terminate();
    })
}
