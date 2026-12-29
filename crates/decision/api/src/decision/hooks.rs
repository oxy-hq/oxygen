//! The engine's [`RunHooks`] over the run's row: stop on cancel or wall time, and checkpoint
//! every finished scoring batch, and every finished level of a per-entity search (DE-24), in
//! `decision_run_scenario_metrics` (ruling R-a4).
//!
//! The engine runs on a blocking thread and the store is async, so every load and save goes
//! through `Handle::block_on`. A failed load is a miss (the batch is recomputed); a failed
//! save fails the run (`DecisionError::Hook`), since a run that cannot checkpoint cannot keep
//! its promise that a finished batch is never recomputed. A save or progress write the
//! claim fence refuses (DE-07) ends the attempt instead: [`DbHooks::superseded`] is set and
//! the engine is cancelled, and the attempt writes nothing more.
//!
//! **A level's save is best effort**, unlike a batch's: one that fails is logged and the run
//! goes on, and past [`MAX_LEVEL_BYTES`] no more are saved. A resume runs again what is not
//! stored. The claim fence holds for it as for a batch.
//!
//! A run that keeps detail recomputes its batches on resume (ruling R9,
//! `oxy_decision::hooks`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use oxy_decision::{BatchKey, BatchTotals, LevelKey, LevelTotals, RunHooks, Stop};
use sea_orm::{DatabaseConnection, DbErr};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use super::store;

/// How long a module call may run past a stop before its isolate is terminated: the engine
/// stops at the next step boundary, and only a call that never returns needs the hammer.
pub const TERMINATE_GRACE: Duration = Duration::from_secs(5);

/// How long the work before the engine's first stop check (the loaders, the stored batches'
/// loads, the `sampler`) may run when the run is already past its deadline, so a late
/// re-claim keeps what was stored while a hung loader is still cut (review I1).
pub const LOADER_ALLOWANCE: Duration = Duration::from_secs(300);

/// The most a run's stored levels may take ([`store::level_bytes`]), whichever attempts stored
/// them. They are per-entity
/// numbers in Oxy's Postgres, so they are kept few and only while the run is open.
pub const MAX_LEVEL_BYTES: usize = 256 << 20;

/// What tests change of a run: a simulated crash (ruling R6), and the levels' limit.
#[derive(Clone, Debug, Default)]
pub struct Fault {
    /// After this many saves (batches and levels) the run stops with no terminal write,
    /// leaving its row `running` and claimable.
    pub crash_after_saves: Option<usize>,
    /// In place of [`MAX_LEVEL_BYTES`].
    pub max_level_bytes: Option<usize>,
    pub crashed: Arc<AtomicBool>,
}

impl Fault {
    pub fn crashed(&self) -> bool {
        self.crashed.load(Ordering::SeqCst)
    }
}

pub struct DbHooks {
    pub db: DatabaseConnection,
    /// The run, and this attempt's claim on it that every write is fenced on.
    pub who: store::Claimant,
    /// Set when the fence refused a write: a later claim holds the run, or it closed.
    pub superseded: Arc<AtomicBool>,
    pub handle: Handle,
    pub cancel: CancellationToken,
    pub deadline: Instant,
    /// Scoring batches finished so far (loaded or run), as `batches_done`.
    pub batches_done: i32,
    pub batches_planned: Option<i32>,
    /// Batches this attempt loaded rather than ran: an earlier attempt drew their inputs.
    pub loaded: usize,
    /// Batches and levels this attempt saved.
    pub saves: usize,
    /// What the run's stored levels take, counted at the first save and added to since.
    pub level_bytes: Option<usize>,
    pub fault: Fault,
    /// Told at every stop check: the watchdog's deadline arm waits for the first ([`Arming`]).
    pub engine_started: Arc<Notify>,
}

impl DbHooks {
    fn progress(&mut self) {
        self.batches_done += 1;
        let progress =
            store::record_progress(&self.db, self.who, self.batches_done, self.batches_planned);
        match self.handle.block_on(progress) {
            Ok(true) => {}
            Ok(false) => self.refused(),
            Err(e) => {
                let run_id = self.who.run_id;
                tracing::warn!(%run_id, error = %e, "decision run: progress not recorded");
            }
        }
    }

    /// A checkpoint was saved: crash here when the test asked for it.
    fn saved(&mut self) {
        self.saves += 1;
        if self.fault.crash_after_saves == Some(self.saves) {
            self.fault.crashed.store(true, Ordering::SeqCst);
        }
    }

    /// [`store::save_level`], or `None` when the run's stored levels leave no room for it.
    fn store_level(&mut self, level: usize, totals: &LevelTotals) -> Result<Option<bool>, DbErr> {
        let stored = match self.level_bytes {
            Some(bytes) => bytes,
            None => (self.handle).block_on(store::stored_level_bytes(&self.db, self.who.run_id))?,
        };
        let with_this = stored.saturating_add(store::level_bytes(totals));
        self.level_bytes = Some(stored);
        if with_this > self.fault.max_level_bytes.unwrap_or(MAX_LEVEL_BYTES) {
            return Ok(None);
        }
        let saved = store::save_level(&self.db, self.who, level, totals);
        let saved = self.handle.block_on(saved)?;
        self.level_bytes = Some(with_this);
        Ok(Some(saved))
    }

    /// The fence refused a write: stop the engine, and end the attempt with no more writes.
    fn refused(&self) {
        self.superseded.store(true, Ordering::SeqCst);
        self.cancel.cancel();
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
        let run_id = self.who.run_id;
        let found = self
            .handle
            .block_on(store::load_batch(&self.db, run_id, key));
        match found {
            Ok(Some(totals)) => {
                self.loaded += 1;
                self.progress();
                Some(totals)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(%run_id, error = %e, "decision run: batch lookup failed; recomputing it");
                None
            }
        }
    }

    fn save(&mut self, _key: &BatchKey, totals: &BatchTotals) -> Result<(), String> {
        let saved = store::save_batch(&self.db, self.who, totals);
        match self.handle.block_on(saved) {
            Ok(true) => {}
            Ok(false) => {
                self.refused();
                return Err(SUPERSEDED.into());
            }
            Err(e) => {
                // Logged here, under the run's id: the run stores only that the save failed.
                let run_id = self.who.run_id;
                tracing::error!(%run_id, error = %e, "decision run: saving a finished batch failed");
                return Err(e.to_string());
            }
        }
        self.progress();
        self.saved();
        Ok(())
    }

    fn load_level(&mut self, key: &LevelKey) -> Option<LevelTotals> {
        let run_id = self.who.run_id;
        let found = store::load_level(&self.db, run_id, key);
        (self.handle.block_on(found))
            .inspect_err(|e| {
                tracing::warn!(%run_id, level = key.level, error = %e, "decision run: level lookup failed; recomputing it");
            })
            .ok()
    }

    fn save_level(&mut self, key: &LevelKey, totals: &LevelTotals) -> Result<(), String> {
        let (run_id, level) = (self.who.run_id, key.level);
        match self.store_level(level, totals) {
            Ok(Some(true)) => {
                self.saved();
                Ok(())
            }
            Ok(Some(false)) => {
                self.refused();
                Err(SUPERSEDED.into())
            }
            Ok(None) => {
                tracing::debug!(%run_id, level, "decision run: its stored levels are at their limit; not saved");
                Ok(())
            }
            Err(e) => {
                tracing::warn!(%run_id, level, error = %e, "decision run: level not saved; a resume would recompute it");
                Ok(())
            }
        }
    }
}

const SUPERSEDED: &str = "a later claim holds the run; this attempt saves nothing more";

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
