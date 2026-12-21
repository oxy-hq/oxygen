//! Durable transport backed by the `agentic_task_queue` database table.
//!
//! Assignments are INSERT-ed by the coordinator and claimed by workers via
//! `FOR UPDATE SKIP LOCKED`. Worker→coordinator messages still flow through
//! an in-memory channel (they are already persisted by the coordinator on
//! receipt). Only the assignment direction needs durability — the single gap
//! that existed with [`super::LocalTransport`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use agentic_core::airconductor::{TaskScope, TerminalWrite};
use agentic_core::delegation::{ClaimEpoch, TaskAssignment, TaskOutcome};
use agentic_core::task_router::{NoopTaskRouter, TaskRouter};
use agentic_core::transport::{
    CoordinatorTransport, TransportError, WorkerMessage, WorkerTransport,
};
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use tokio::sync::{Mutex, Notify, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use crate::crud;

mod adopt;
mod beat;
mod claims;
mod dead_letter;
mod parked;
mod process;
mod recv;
mod retry;

use process::build_worker_id;
pub use process::{
    begin_shutdown, is_shutting_down, process_worker_id, process_worker_id_if_initialized,
    shutdown_signal,
};

use claims::{ClaimTokens, Heartbeats, fence};

/// Default interval for polling the queue when no notification arrives.
///
/// 10s is the backstop, *not* the dispatch latency target. With a real
/// [`crate::router::PostgresTaskRouter`] wired in, NOTIFY-driven wakes
/// land within milliseconds; this fallback only fires when a wake was
/// missed (listener disconnected, in-process Notify permit consumed
/// before a waiter parked, etc). Tightening it back to 1s would burn
/// ~1 DB query/sec per worker process at idle for no real-world gain
/// — most of the time we should be parked on `Notify::notified()`.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(10);

/// Durable transport that persists task assignments in the database.
///
/// The coordinator inserts assignments; workers poll the table. A `Notify`
/// provides instant wake-up when a new task is enqueued, with a fallback
/// poll interval.
pub struct DurableTransport {
    db: DatabaseConnection,
    /// What this transport's dead letters and reaper end a run through: the
    /// run ledger port and the observers told of each root they fail (domain
    /// AC0b, AC1e-0c). Required: the host's, or `RunObservers::none()`.
    dead_letter: crud::DeadLetterPorts,
    /// Unique identifier for this worker process.
    worker_id: String,

    /// Worker → Coordinator: events and outcomes (in-memory, ephemeral).
    message_tx: mpsc::Sender<WorkerMessage>,
    message_rx: Mutex<mpsc::Receiver<WorkerMessage>>,

    /// Wake signal: coordinator notifies when a new task is enqueued.
    new_task_notify: Notify,

    /// Cancel tokens, keyed by task id and claim. A Stop fires every claim of
    /// the task; a heartbeat that loses its claim fires only its own, so a
    /// later re-claim of the row never starts cancelled.
    cancel_tokens: ClaimTokens,

    /// The live heartbeat ticker of each claimed task: at most one per
    /// `task_id`, and always the newest claim's.
    ///
    /// A suspended task keeps its ticker running (see `Worker::handle_task`),
    /// so the resume path hands the same `task_id` to a *second* driver — a new
    /// claim — while the first driver's ticker is still alive. The heartbeat
    /// predicate carries `claim_epoch`, so the first ticker can no longer keep
    /// the new claim looking alive: its next beat matches no row. This registry
    /// is what ends it promptly, and cancels the stale execution it belonged to
    /// (see [`claims::Heartbeats::register`]), rather than leaving that to the
    /// next beat.
    ///
    /// Entries are removed at every point this process hands the claim back, so
    /// the map tracks live claims rather than history — with one exception: a
    /// driver that dies without any terminal write through [`Self::send`] (the
    /// `agentic-pipeline` virtual workers can only cancel their own token)
    /// leaves an entry until that `task_id` is claimed again. Bounded by run
    /// lifetime for the per-run transports, and inert either way.
    heartbeats: Heartbeats,

    /// Poll interval when no notification arrives.
    poll_interval: Duration,

    /// Optional task-tree scope. When set, [`recv_assignment`] only claims
    /// tasks whose `task_id` is exactly this value or starts with
    /// `"<value>."` (children/grandchildren by the
    /// `<parent>.<seq>` naming convention).
    ///
    /// The per-request `spawn_automation_run_drive` path sets this to the
    /// run id so its worker doesn't poach tasks from a sibling run's
    /// coordinator — when that happens, the wrong coordinator receives the
    /// outcome (the task isn't in its in-memory `self.tasks` map),
    /// `handle_done` early-returns, and the right coordinator hangs
    /// waiting for an outcome that already arrived elsewhere.
    ///
    /// When unset, [`recv_assignment`] claims nothing. Every transport a
    /// production worker drains is scoped; the unscoped ones (the recovery
    /// loops' and admin's) only reap, prune and enqueue.
    task_id_root: Option<String>,

    /// Retry the root task per its queue row's policy when it fails, rather
    /// than reporting the failure. Off unless the run's driver opts in; see
    /// [`Self::retry_failed_root`].
    retry_root: AtomicBool,

    /// Cross-process wake source.
    ///
    /// In a single process, [`Self::new_task_notify`] handles wakes
    /// instantly — `assign()` calls `notify_one()` in the same address
    /// space. But assignments enqueued by a *different* app instance
    /// never touch our in-memory Notify; the only signal is the row
    /// landing in `agentic_task_queue`. The router (via Postgres
    /// LISTEN/NOTIFY in production, [`NoopTaskRouter`] in tests) is
    /// what makes those cross-process wakes fast — without it, workers
    /// would wait the full [`DEFAULT_POLL_INTERVAL`] before noticing.
    router: Arc<dyn TaskRouter>,

    /// Retires this transport's worker loop.
    ///
    /// [`WorkerTransport::recv_assignment`] is an infinite loop with no other
    /// exit: it returns `Some` on a claim and `continue`s on everything else.
    /// `Worker::run` breaks only on `None`, so without this a worker spawned
    /// for one run polls the queue **forever after that run is terminal** —
    /// and the per-run drive path spawns one worker per run. Each survivor
    /// costs a `claim_task_under_root` round-trip per poll interval and, more
    /// expensively, a standing place in sqlx's FIFO pool-waiter queue.
    ///
    /// That is the shape behind the 2026-09-01 outage: connections climbed with
    /// the number of runs a process had ever driven — 113 to the server's
    /// ceiling over a day — until Postgres refused new clients and every API
    /// request waited the full `ACQUIRE_TIMEOUT` behind retired pollers.
    ///
    /// Cancelled by whoever owns the run once its coordinator is finished.
    worker_loop_cancel: CancellationToken,

    /// Sub-second offset added to this transport's pool-starvation backoff.
    ///
    /// Per **instance**, not per worker id: [`Self::worker_id`] is
    /// process-stable (`process_worker_id`), so deriving the offset from it
    /// would hand every co-located claimer the identical delay and desynchronise
    /// nothing — which is precisely the pile-up the backoff exists to break up.
    backoff_offset_ms: u64,
}

/// Hands each `DurableTransport` in this process a distinct backoff offset.
static BACKOFF_OFFSET_SEQ: AtomicU64 = AtomicU64::new(0);

impl DurableTransport {
    /// Create a new durable transport.
    ///
    /// Uses [`NoopTaskRouter`] — workers wake only on in-process
    /// `assign()` or the 10s backstop poll. For production deployments
    /// with multi-instance scaling, use [`Self::with_router`] and pass
    /// a [`crate::router::PostgresTaskRouter`] so cross-instance
    /// enqueues wake workers within milliseconds.
    pub fn new(db: DatabaseConnection, dead_letter: &crud::DeadLetterPorts) -> Arc<Self> {
        Self::with_config(db, DEFAULT_POLL_INTERVAL, dead_letter)
    }

    /// Create with custom poll interval (useful for testing).
    pub fn with_config(
        db: DatabaseConnection,
        poll_interval: Duration,
        dead_letter: &crud::DeadLetterPorts,
    ) -> Arc<Self> {
        Self::with_config_and_root(
            db,
            poll_interval,
            None,
            Arc::new(NoopTaskRouter),
            dead_letter,
        )
    }

    /// Create a transport whose worker only sees tasks under the given root.
    ///
    /// `root_task_id` typically equals the run id of the automation this
    /// transport's coordinator owns. Children spawned by that coordinator
    /// follow the `<root>.<n>` naming convention and are also claimed by
    /// this transport's worker; tasks belonging to other runs are skipped.
    pub fn new_scoped(
        db: DatabaseConnection,
        root_task_id: String,
        dead_letter: &crud::DeadLetterPorts,
    ) -> Arc<Self> {
        Self::with_config_and_root(
            db,
            DEFAULT_POLL_INTERVAL,
            Some(root_task_id),
            Arc::new(NoopTaskRouter),
            dead_letter,
        )
    }

    /// Create a transport that uses the given router for cross-process
    /// wake notifications.
    ///
    /// Production callers: pass a process-shared
    /// [`crate::router::PostgresTaskRouter`] so every automation run on
    /// this instance benefits from the same LISTEN connection rather
    /// than opening one per run. The router is cheap to clone (it's
    /// just an `Arc` to the shared listener state).
    pub fn with_router(
        db: DatabaseConnection,
        router: Arc<dyn TaskRouter>,
        root_task_id: Option<String>,
        dead_letter: &crud::DeadLetterPorts,
    ) -> Arc<Self> {
        Self::with_config_and_root(db, DEFAULT_POLL_INTERVAL, root_task_id, router, dead_letter)
    }

    fn with_config_and_root(
        db: DatabaseConnection,
        poll_interval: Duration,
        task_id_root: Option<String>,
        router: Arc<dyn TaskRouter>,
        dead_letter: &crud::DeadLetterPorts,
    ) -> Arc<Self> {
        let (message_tx, message_rx) = mpsc::channel(1024);
        let worker_id = build_worker_id();
        Arc::new(Self {
            db,
            dead_letter: dead_letter.clone(),
            worker_id,
            message_tx,
            message_rx: Mutex::new(message_rx),
            new_task_notify: Notify::new(),
            cancel_tokens: ClaimTokens::default(),
            heartbeats: Heartbeats::default(),
            poll_interval,
            task_id_root,
            retry_root: AtomicBool::new(false),
            router,
            worker_loop_cancel: CancellationToken::new(),
            // Spread across the sub-second window; wraps harmlessly.
            backoff_offset_ms: (BACKOFF_OFFSET_SEQ.fetch_add(97, Ordering::Relaxed)) % 1_000,
        })
    }

    /// Retire this transport's worker loop: the next [`recv_assignment`] returns
    /// `None`, so `Worker::run` breaks and the task ends.
    ///
    /// Call once the coordinator that owns this transport's run tree has
    /// finished — at that point nothing can legitimately be claimed under this
    /// root again, and a poller that keeps asking is pure cost. See
    /// [`Self::worker_loop_cancel`] for what that cost was.
    ///
    /// Idempotent, and safe to call from any task.
    ///
    /// [`recv_assignment`]: WorkerTransport::recv_assignment
    pub fn retire_worker_loop(&self) {
        self.worker_loop_cancel.cancel();
    }

    /// Wake any polling workers so they check the queue immediately.
    ///
    /// Used by recovery after re-queuing tasks — the normal `assign()` path
    /// calls this internally, but `requeue_task()` bypasses the transport.
    pub fn notify_new_task(&self) {
        self.new_task_notify.notify_waiters();
    }

    /// Stop the heartbeat ticker of exactly `claim` of `task_id`, if it is still
    /// the registered one, and forget that claim's cancel token.
    ///
    /// Called from exactly the points where this process stops owning the
    /// claim — a terminal outcome and a deferral that hands the row back. A
    /// *suspension* is deliberately not one of them: the row stays `claimed`
    /// and the ticker is what says so. Keyed by claim, so a stale execution
    /// ending can never retire the ticker of this process's re-claim.
    fn retire_heartbeat(&self, task_id: &str, claim: ClaimEpoch, why: &'static str) {
        self.heartbeats.retire(task_id, claim, why);
        self.cancel_tokens.release(task_id, claim);
    }

    /// Stamp a terminal status, retrying a failed write, and only then retire
    /// the heartbeat.
    ///
    /// The ticker must outlive the write: retiring it first leaves a window
    /// where the row is `claimed`, un-beaten, and a failed write leaves it
    /// there until the reaper requeues the finished task for a second run.
    /// Retired on success and when retries are exhausted alike.
    async fn stamp_terminal<F, Fut>(
        &self,
        task_id: &str,
        claim: ClaimEpoch,
        why: &'static str,
        op: F,
    ) -> Result<TerminalWrite, sea_orm::DbErr>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<TerminalWrite, sea_orm::DbErr>>,
    {
        let result =
            retry_terminal_write(task_id, TERMINAL_WRITE_ATTEMPTS, TERMINAL_WRITE_BACKOFF, op)
                .await;
        self.retire_heartbeat(task_id, claim, why);
        result
    }

    /// Stamp a terminal outcome on the queue row this execution's claim holds.
    /// Returns what, if anything, should reach the coordinator.
    async fn stamp_outcome(
        &self,
        task_id: &str,
        claim: ClaimEpoch,
        outcome: &TaskOutcome,
    ) -> Forward {
        let Some(result) = self.write_outcome(task_id, claim, outcome).await else {
            return Forward::Nothing;
        };
        match result {
            Ok(TerminalWrite::Stamped) => {}
            // The row is already terminal — first terminal status wins.
            // `CoordinatorTransport::cancel` fires the in-memory token
            // BEFORE it awaits its DB write, so on a user Stop either
            // side can reach the row first: the worker's own
            // `Cancelled` (this arm's `cancel_queued_task_owned`) or
            // the requester's `cancel_queued_task`. Both write
            // `cancelled` and each is a no-op once the other has
            // landed, so the order is immaterial. This arm is reached
            // when the requester wins, or when the task finished on
            // its own a moment before. Nothing is lost.
            Ok(TerminalWrite::AlreadyTerminal) => tracing::debug!(
                task_id,
                "queue row was already terminal; keeping the first status"
            ),
            // Root tasks registered via `Coordinator::register_root`
            // are driven by a virtual worker and never published as an
            // assignment, so they have no queue row to stamp. Routine.
            Ok(TerminalWrite::NoRow) => {
                tracing::trace!(task_id, "no queue row for this task; nothing to stamp")
            }
            // The one case worth a warning: a different claim holds the row —
            // a peer, or this process's own re-claim — so this execution's
            // work is being discarded by the queue. Nothing was written.
            Ok(TerminalWrite::NotOwned) => {
                tracing::warn!(
                    task_id,
                    claim,
                    worker_id = %self.worker_id,
                    "outcome not recorded: this claim was lost (released on shutdown, \
                     reaped, or re-claimed)"
                );
                return self.stale_outcome_forward(task_id).await;
            }
            Err(e) => tracing::warn!(
                task_id,
                "failed to update queue status after {TERMINAL_WRITE_ATTEMPTS} attempts \
                 (the reaper will requeue the row): {e}"
            ),
        }
        Forward::AsReported
    }

    /// The terminal write for `outcome`, or `None` when it must not be stamped.
    ///
    /// Every terminal write is scoped to `self.worker_id` AND this execution's
    /// claim. The outcome can arrive after the claim was lost and a peer — or
    /// this very process, whose `worker_id` is stable — re-claimed the row;
    /// stamping it terminal then would strand the re-claim's live work. See
    /// `crud::queue::set_terminal_status_owned`.
    async fn write_outcome(
        &self,
        task_id: &str,
        claim: ClaimEpoch,
        outcome: &TaskOutcome,
    ) -> Option<Result<TerminalWrite, sea_orm::DbErr>> {
        let fence = fence(claim);
        let db = &self.db;
        let w = self.worker_id.as_str();
        let result = match outcome {
            // Intercepted by the worker before it reaches a transport;
            // if it gets here the worker's translation was bypassed.
            TaskOutcome::Deferred { .. } => {
                tracing::error!(
                    target: "transport",
                    %task_id,
                    "Deferred arrived as an Outcome; worker translation bypassed. \
                     Leaving the claim alone rather than stamping it terminal."
                );
                return None;
            }
            TaskOutcome::Done { .. } => {
                self.stamp_terminal(task_id, claim, "task done", || {
                    crud::complete_queue_task(db, task_id, w, fence)
                })
                .await
            }
            // The error stays on the row, so the task says why it failed.
            TaskOutcome::Failed(error) => {
                self.stamp_terminal(task_id, claim, "task failed", || {
                    crud::fail_queue_task_recording(db, task_id, w, fence, error)
                })
                .await
            }
            TaskOutcome::Cancelled => {
                self.stamp_terminal(task_id, claim, "task cancelled", || {
                    crud::cancel_queued_task_owned(db, task_id, w, fence)
                })
                .await
            }
            // Suspended is not terminal — the row stays `claimed` so it
            // can resume, and the heartbeat ticker stays running to say
            // so. Retiring it here is exactly the bug this arm's
            // silence used to cause; see `Worker::handle_task`.
            TaskOutcome::Suspended { .. } => Ok(TerminalWrite::Stamped),
        };
        Some(result)
    }

    /// What an outcome from an execution that no longer holds its claim
    /// should become on its way to the coordinator.
    ///
    /// While the row is `queued`/`claimed`, whoever runs it now reports the
    /// run; forwarding the stale outcome would settle the task under them. A
    /// terminal or absent row is forwarded: a Stop from another process reaches
    /// this task as a lost claim, and a reaped row that was then stopped has no
    /// other reporter. A failed status read forwards too. A row the reaper
    /// dead-lettered under this execution is reported as the dead-letter
    /// ([`dead_letter::reported_for_dead_row`]): this execution is the run's
    /// live driver, the one the reaper leaves the run to.
    async fn stale_outcome_forward(&self, task_id: &str) -> Forward {
        match crud::get_queue_entry(&self.db, task_id).await {
            Ok(Some(row)) if matches!(row.queue_status.as_str(), "queued" | "claimed") => {
                tracing::info!(
                    target: "transport",
                    %task_id,
                    "stale execution's outcome not reported; the row's current holder owns it"
                );
                Forward::Nothing
            }
            Ok(Some(row)) if row.queue_status == "dead" => Forward::FromDeadRow(Box::new(row)),
            _ => Forward::AsReported,
        }
    }

    // `heartbeat` / `spawn_heartbeat` inherent methods removed: they duplicated
    // the `WorkerTransport` impl below with a *divergent* contract (the
    // inherent one returned `Result<bool>` where the trait returns
    // `Result<()>`), so `t.heartbeat(&id)` meant different things depending
    // only on whether the receiver was concrete or `dyn`. Every production
    // call site goes through the trait — `Worker::handle_task`,
    // `pipeline::recovery::spawn_virtual_worker`, and `pipeline`'s root-task
    // driver all hold `Arc<dyn WorkerTransport>` — so the inherent pair was
    // reachable only from itself.

    /// Run a single reaper cycle: re-queue stale tasks, dead-letter exhausted ones.
    ///
    /// Returns the split requeued/dead-lettered counts.
    pub async fn run_reaper(&self) -> crud::ReapOutcome {
        match crud::reap_stale_tasks(&self.db, &self.dead_letter).await {
            Ok(outcome) => {
                if outcome.total() > 0 {
                    tracing::info!(
                        target: "agentic",
                        requeued = outcome.requeued,
                        dead_lettered = outcome.dead_lettered,
                        "reaper: reclaimed stale tasks"
                    );
                    // Wake workers so they can pick up re-queued tasks.
                    self.new_task_notify.notify_waiters();
                }
                outcome
            }
            Err(e) => {
                tracing::error!("reaper failed: {e}");
                crud::ReapOutcome::default()
            }
        }
    }

    /// Prune old terminal rows from `agentic_task_queue`. Mirrors
    /// [`Self::run_reaper`] for the admin manual-trigger path; the periodic
    /// version lives in `background`. Returns rows deleted.
    pub async fn run_retention(
        &self,
        completed_ttl: Option<std::time::Duration>,
        dead_ttl: Option<std::time::Duration>,
    ) -> u64 {
        match crud::purge_old_terminal_tasks(&self.db, completed_ttl, dead_ttl).await {
            Ok(count) => {
                if count > 0 {
                    tracing::info!(count, "retention: pruned old terminal task-queue rows");
                }
                count
            }
            Err(e) => {
                tracing::error!("retention failed: {e}");
                0
            }
        }
    }

    // `spawn_reaper` removed: live reaping is now the responsibility of
    // [`crate::background::start`], which runs a single process-level
    // task per app instance. The old per-transport spawn was dead code
    // (no production caller) — see commit history for the audit trail.
}

#[async_trait]
impl CoordinatorTransport for DurableTransport {
    async fn assign(&self, assignment: TaskAssignment) -> Result<(), TransportError> {
        self.cancel_tokens.arm(&assignment.task_id);

        // Persist the assignment in the queue. A scoped transport
        // (`task_id_root` set — every per-run interactive coordinator)
        // owns this task's tree, so the global claim path must not poach
        // it; an unscoped transport (the global/recovery driver) enqueues
        // work that no co-located coordinator owns.
        let scope = if self.task_id_root.is_some() {
            TaskScope::Scoped
        } else {
            TaskScope::Global
        };
        crud::enqueue_task(
            &self.db,
            &assignment.task_id,
            &assignment.run_id,
            assignment.parent_task_id.as_deref(),
            &assignment.spec,
            assignment.policy.as_ref(),
            scope,
        )
        .await
        .map_err(|e| TransportError::Other(format!("enqueue failed: {e}")))?;

        // Wake any polling worker immediately.
        self.new_task_notify.notify_one();

        Ok(())
    }

    async fn recv(&self) -> Option<WorkerMessage> {
        self.message_rx.lock().await.recv().await
    }

    fn try_recv(&self) -> Option<WorkerMessage> {
        self.message_rx.try_lock().ok()?.try_recv().ok()
    }

    async fn cancel(&self, task_id: &str) -> Result<(), TransportError> {
        // Fire the in-memory token FIRST. A Stop must reach a running task
        // even when the queue write below fails: the callers' forwarders are
        // one-shot, so a Stop lost here is lost for good.
        self.cancel_tokens.stop(task_id);

        // A row waiting out a retry's backoff has no execution to report the
        // Stop; report it here or the coordinator waits for ever.
        if self.cancel_waiting_retry(task_id).await {
            return Ok(());
        }

        crud::cancel_queued_task(&self.db, task_id)
            .await
            .map_err(|e| TransportError::Other(format!("cancel failed: {e}")))
    }

    async fn cancel_subtree(&self, root_task_id: &str) -> Result<(), TransportError> {
        // Fire tokens for the root and every descendant before touching the
        // DB. Child ids are formatted as `{parent_id}.{counter}` by
        // `Coordinator::handle_suspended`, so every descendant's task_id
        // starts with `"{root_task_id}."`.
        self.cancel_tokens.stop_subtree(root_task_id);

        // Then the root's queue entry; its error is returned only after every
        // token has fired.
        self.cancel(root_task_id).await
    }
}

/// What [`DurableTransport::stamp_outcome`] decided about reaching the
/// coordinator.
enum Forward {
    /// Nothing: the outcome is not this execution's to report.
    Nothing,
    /// The outcome as the task reported it.
    AsReported,
    /// The row was dead-lettered under this execution; report it from the row.
    FromDeadRow(Box<crate::entity::task_queue::Model>),
}

/// Attempts at a terminal queue write before giving up. Bounded and small: a
/// longer outage is the reaper's job, not this task's.
const TERMINAL_WRITE_ATTEMPTS: u32 = 4;
/// Pause between terminal-write attempts, doubled each retry.
const TERMINAL_WRITE_BACKOFF: Duration = Duration::from_millis(250);

/// Run `op` up to `attempts` times, backing off between failures. Does not
/// retry once the process is shutting down — the co-located DB is going away
/// and the graceful release owns the row from there.
async fn retry_terminal_write<F, Fut>(
    task_id: &str,
    attempts: u32,
    backoff: Duration,
    mut op: F,
) -> Result<TerminalWrite, sea_orm::DbErr>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<TerminalWrite, sea_orm::DbErr>>,
{
    let mut delay = backoff;
    let mut attempt = 1;
    loop {
        match op().await {
            Ok(w) => return Ok(w),
            Err(e) if attempt >= attempts || is_shutting_down() => return Err(e),
            Err(e) => {
                tracing::warn!(
                    task_id,
                    attempt,
                    "terminal queue write failed, retrying: {e}"
                );
                tokio::time::sleep(delay).await;
                delay = delay.saturating_mul(2);
                attempt += 1;
            }
        }
    }
}

/// Is this the connection pool refusing to hand out a connection, rather than
/// a query or connectivity error?
///
/// `sea_orm` surfaces a pool-acquire timeout as [`sea_orm::DbErr::ConnectionAcquire`].
/// The string fallback catches the same condition arriving wrapped (e.g. as a
/// `Conn(SqlxError(PoolTimedOut))`), which is what the prod logs actually
/// showed: `"Failed to acquire connection from pool: Connection pool timed out"`.
/// The classification only chooses a backoff, so a false negative costs the old
/// behaviour and nothing worse.
fn is_pool_acquire_failure(err: &sea_orm::DbErr) -> bool {
    if matches!(err, sea_orm::DbErr::ConnectionAcquire(_)) {
        return true;
    }
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("acquire connection from pool") || msg.contains("pool timed out")
}

/// Backoff for a claim poll that could not get a connection.
///
/// Exponential from 1s to a 30s ceiling, plus this transport's own sub-second
/// offset so co-located claimers do not re-synchronise onto the same instant
/// and rebuild the pile-up this exists to break up. The offset is assigned per
/// instance at construction rather than drawn from an RNG, so the schedule
/// stays reproducible under test and this needs no new dependency.
fn pool_starvation_backoff(streak: u32, offset_ms: u64) -> std::time::Duration {
    const BASE_MS: u64 = 1_000;
    const CEILING_MS: u64 = 30_000;
    // `streak` is 1-based; shift by at most 5 so the multiply can never wrap.
    let shift = streak.saturating_sub(1).min(5);
    let capped = BASE_MS.saturating_mul(1u64 << shift).min(CEILING_MS);
    std::time::Duration::from_millis(capped + offset_ms)
}

#[async_trait]
impl WorkerTransport for DurableTransport {
    async fn recv_assignment(&self) -> Option<TaskAssignment> {
        self.recv_inner(None)
            .await
            .map(|(assignment, _)| assignment)
    }

    /// Takes the slot before each claim and holds none while idle — see
    /// [`recv`].
    async fn recv_admitted(
        &self,
        slots: &Arc<Semaphore>,
    ) -> Option<(TaskAssignment, OwnedSemaphorePermit)> {
        let (assignment, slot) = self.recv_inner(Some(slots)).await?;
        Some((
            assignment,
            slot.expect("recv_inner holds a slot for every claim it is given slots for"),
        ))
    }

    async fn send(&self, msg: WorkerMessage) -> Result<(), TransportError> {
        // A failure the root's retry policy absorbs reports nothing.
        let Some(msg) = self.retry_or_report(msg).await else {
            return Ok(());
        };
        // On terminal outcomes, update the queue entry.
        match &msg {
            // A deferral returns the task to the queue unrun, invisible for
            // `delay_secs`. Scoped to `self.worker_id` for the same reason
            // every terminal write is: this can arrive after graceful release
            // handed our claims back and a peer re-claimed the row, and
            // deferring a peer's live task would strand it.
            //
            // Deliberately NOT forwarded to the coordinator: it produced no
            // outcome, and a coordinator that saw one would accumulate a
            // result for a task that never ran.
            WorkerMessage::Defer {
                task_id,
                delay_secs,
                max_wait_secs,
                reason,
                claim_epoch,
            } => {
                use crud::DeferOutcome;
                // The row goes back to the queue unrun, so this process stops
                // owning the claim — stop proving otherwise.
                self.retire_heartbeat(task_id, *claim_epoch, "task deferred");
                match crud::defer_task(
                    &self.db,
                    task_id,
                    &self.worker_id,
                    fence(*claim_epoch),
                    *delay_secs as i64,
                    *max_wait_secs as i64,
                )
                .await
                {
                    Ok(DeferOutcome::Deferred) => {
                        tracing::info!(
                            target: "transport",
                            %task_id, delay_secs, %reason,
                            "task returned to the queue, deferred"
                        );
                    }
                    // Waited past the domain's ceiling. The coordinator hears
                    // it as `Failed` and the run ends — see `dead_letter`.
                    Ok(DeferOutcome::DeadLettered) => {
                        self.on_deferral_dead_lettered(
                            task_id,
                            *claim_epoch,
                            *max_wait_secs,
                            reason,
                        )
                        .await;
                    }
                    Ok(DeferOutcome::NotHeld) => {
                        tracing::warn!(
                            target: "transport",
                            %task_id,
                            "defer skipped: this worker no longer holds the claim"
                        );
                    }
                    Err(e) => {
                        tracing::error!(
                            target: "transport",
                            %task_id, error = %e,
                            "failed to defer task; it stays claimed until the reaper \
                             reclaims it at the visibility timeout"
                        );
                    }
                }
                return Ok(());
            }
            WorkerMessage::Outcome {
                task_id,
                outcome,
                claim_epoch,
            } => {
                // The write is fenced on the execution's own claim, so an
                // execution that lost it matches no row — whether a peer or
                // this very process holds the row now.
                match self.stamp_outcome(task_id, *claim_epoch, outcome).await {
                    Forward::Nothing => return Ok(()),
                    Forward::AsReported => {}
                    Forward::FromDeadRow(row) => {
                        let outcome = dead_letter::reported_for_dead_row(&row, outcome.clone());
                        let msg = WorkerMessage::Outcome {
                            task_id: task_id.clone(),
                            outcome,
                            claim_epoch: *claim_epoch,
                        };
                        return self
                            .message_tx
                            .send(msg)
                            .await
                            .map_err(|_| TransportError::ChannelClosed);
                    }
                }
            }
            WorkerMessage::Event { .. } => {
                // Events don't affect queue status.
            }
        }

        // Forward to coordinator via in-memory channel.
        self.message_tx
            .send(msg)
            .await
            .map_err(|_| TransportError::ChannelClosed)
    }

    fn cancellation_token(&self, task_id: &str, claim_epoch: ClaimEpoch) -> CancellationToken {
        self.cancel_tokens.token(task_id, claim_epoch)
    }

    async fn heartbeat(
        &self,
        task_id: &str,
        claim_epoch: ClaimEpoch,
    ) -> Result<(), TransportError> {
        // The trait signature can't carry "you no longer own this"; a lost
        // claim is a legitimate shutdown race, not a transport failure, so it
        // maps to `Ok`. The ticker below is what actually needs to react.
        crud::update_queue_heartbeat(&self.db, task_id, &self.worker_id, fence(claim_epoch))
            .await
            .map(|_| ())
            .map_err(|e| TransportError::Other(format!("heartbeat failed: {e}")))
    }

    fn spawn_heartbeat(
        &self,
        task_id: &str,
        claim_epoch: ClaimEpoch,
        interval: Duration,
    ) -> CancellationToken {
        let ticker = CancellationToken::new();
        // A newer claim of this task makes the older execution stale by
        // definition: stop its ticker and the execution itself. Its next beat
        // would have read `Lost` anyway (the predicate carries the epoch); this
        // just does not wait for it.
        if let Some(stale) = self.heartbeats.register(task_id, claim_epoch, &ticker) {
            tracing::info!(
                task_id,
                stale,
                claim_epoch,
                "superseded by a newer claim; cancelling the older execution"
            );
            self.cancel_tokens.cancel_claim(task_id, stale);
            self.cancel_tokens.release(task_id, stale);
        }
        let ctx = beat::BeatCtx {
            task_id: task_id.to_string(),
            claim: claim_epoch,
            ticker: ticker.clone(),
            // The same token `Worker::handle_task` forwards into the executing
            // task, so firing it stops the task itself.
            task_token: self.cancel_tokens.token(task_id, claim_epoch),
            // Strictly under the interval: one hung acquire must not eat the
            // visibility window.
            beat_timeout: interval.mul_f32(0.6),
        };
        beat::spawn_ticker(self.db.clone(), self.worker_id.clone(), ctx, interval);
        ticker
    }
}

#[cfg(test)]
mod pool_backoff_tests;

#[cfg(test)]
mod terminal_retry_tests;
