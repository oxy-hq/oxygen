//! Airconductor's plain vocabulary (domain AC1a), the job orchestrator's (not
//! the FSM [`crate::orchestrator`]): what a worker hands the
//! coordinator for a running task, the ownership regime and terminal-write
//! outcome of a queue row, the worker's heartbeat and the coordinator's
//! delegation timeout, and the run-event wake contract between the run record
//! and the queue's LISTEN connection.
//!
//! Moved here from `agentic_runtime::orchestrator::{worker, crud::queue,
//! coordinator}` and `agentic_runtime::lifecycle::remote_wake`, which re-export
//! each item at its old path. When the orchestrator leaves agentic-runtime as
//! its queue and worker crates (AC1), these are what agentic-runtime and both
//! of those crates name in common, and none of the three may depend on another.

use std::time::Duration;

use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::delegation::TaskOutcome;

/// Ownership regime for a queued task — decides whether the global recovery
/// selections may hand its run to another driver.
///
/// Stamped onto `agentic_task_queue.scope_owned` at INSERT and preserved
/// across `claimed -> queued` reaping. A `queued` [`TaskScope::Scoped`] row
/// keeps its run out of `crud::find_stuck_runs` and is not what
/// `crud::find_pending_global_runs` selects, so the run is never
/// poached out from under the co-located coordinator that owns its tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskScope {
    /// A co-located scoped coordinator owns this task's tree (every
    /// interactive HTTP/CLI run today). The global recovery path must skip it.
    Scoped,
    /// No in-process driver owns this task — scheduler-seeded or
    /// crash-orphaned. The global/recovery loop is responsible for it.
    Global,
}

impl TaskScope {
    /// `true` for [`TaskScope::Scoped`] — the value written to
    /// `agentic_task_queue.scope_owned`.
    pub fn is_owned(self) -> bool {
        matches!(self, TaskScope::Scoped)
    }
}

/// What an ownership-scoped terminal write actually did.
///
/// A plain `bool` conflated four genuinely different situations, and the one
/// that matters operationally — "a peer owns this row, so this process's work
/// is orphaned" — is the *rarest* of them. Callers that logged every `false`
/// as a lost claim warned on two routine, entirely healthy paths (an ordinary
/// user cancel, and any externally-driven root task), which is how a warning
/// stops being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalWrite {
    /// The row was live and owned by this worker; it now carries the requested
    /// status. The overwhelmingly common case.
    Stamped,
    /// The row is **already terminal and still owned by this worker** — most
    /// often because the requester cancelled it (`cancel_queued_task` leaves
    /// `worker_id` in place) a moment before the worker reported its own
    /// outcome. The first terminal status wins and this write is a no-op.
    /// Nothing is wrong and nothing is lost.
    AlreadyTerminal,
    /// No queue row exists for this task at all. Normal for root tasks
    /// registered via `Coordinator::register_root`, which publishes no
    /// assignment and therefore no queue row — every interactive
    /// analytics/builder run reports its outcome this way.
    NoRow,
    /// A **different** worker holds the row. This is the hazard the ownership
    /// predicate exists for: this process's outcome is being discarded by the
    /// queue, and it is the only variant worth a warning.
    NotOwned,
}

/// Handle to a running task, returned by `TaskExecutor::execute`.
///
/// Events are pre-serialized `(event_type, payload)` pairs — the worker
/// forwards them to the coordinator without inspecting domain-specific content.
pub struct ExecutingTask {
    /// Pre-serialized events from the running task.
    pub events: mpsc::Receiver<(String, Value)>,
    /// Outcomes from the task. A pipeline may produce multiple outcomes
    /// (e.g. `Suspended` followed by `Done` after resume).
    pub outcomes: mpsc::Receiver<TaskOutcome>,
    /// Cancel the task.
    pub cancel: CancellationToken,
    /// Send an answer to resume a suspended task.
    ///
    /// For pipelines, this feeds the orchestrator's internal suspend/resume
    /// loop.  For automations and other tasks that don't suspend, this is `None`.
    pub answers: Option<mpsc::Sender<String>>,
}

/// How often a worker re-stamps `agentic_task_queue.last_heartbeat` for a task
/// it holds.
///
/// **Must stay well under `visibility_timeout_secs`** (default 60s, set in
/// `crud::queue::enqueue_task`): that ratio is the entire liveness contract
/// between a worker and the reaper. Every driver that claims a task — the
/// pooled `Worker` here and the two virtual workers in `agentic-pipeline` —
/// uses this same value, so the relationship is stated once rather than
/// re-derived per call site.
pub const HEARTBEAT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(15);

/// How long a task may sit `WaitingOnChildren` before the coordinator fails it.
///
/// **Sized from the slowest legitimate delegated step, not from taste.** On
/// oxy-dev over 90 days, of 160 airway runs that reached `done`: p99 was 1h25m
/// and the max 1h41m, with 14 (8.8%) over 30 minutes and 8 (5%) over an hour.
/// The previous 30-minute value therefore sat *inside* the real distribution —
/// it would have failed roughly one in eleven legitimately-successful pipelines
/// once delegated steps stopped being silently re-run. (Before oxy#2927 that
/// was invisible: a delegating step was re-queued at the 60s visibility timeout
/// and dead-lettered after `max_claims`, so nothing survived long enough to
/// reach this ceiling.)
///
/// 4h is ~2.4x the observed max — enough that a slow upstream day or a backfill
/// does not need a code change — while staying comfortably inside airway's
/// `LEASE_TTL_SECS` (6h). That ordering is the point: the coordinator times out
/// *first*, so an operator gets "delegation timed out" naming the children
/// instead of a pipeline that looks merely slow.
///
/// What that does **not** buy is releasing the lease.
/// `run_loop::check_suspend_timeouts` fails the parent but never cancels its
/// children — unlike the FailFast and human-override paths, which do — so a hung
/// airway child keeps running and keeps its lease row until the child's own
/// terminal path or the 6h TTL. The timeout buys the *signal*, not the
/// reclamation. (Cancelling children on timeout is the obvious follow-up; it is
/// a behaviour change with its own blast radius, and a contended child can
/// legitimately sit deferred for up to `AIRWAY_LEASE_MAX_WAIT_SECS` = 12h, so it
/// wants its own change rather than riding along with a constant.)
///
/// The cost of one global value: this also bounds sub-automations and loop
/// fan-outs, which finish in seconds (`workflow_step` max: 22s), so a genuinely
/// hung one of those now takes 4h to surface instead of 30m. Accepted because
/// this is a backstop, not the primary signal — a stuck run is visible in the
/// UI and the internal-jobs admin long before. If that trade ever stops paying,
/// the fix is a per-step ceiling (the `TaskPolicy` on the delegation already
/// carries per-task settings), not a lower global one that re-breaks airway.
///
/// `SuspendedHuman` is deliberately exempt — see `run_loop::check_suspend_timeouts`.
///
/// Public so the layer that can see both this and `agentic-airway` can *enforce*
/// the ordering rather than just describe it; `agentic-runtime` must not depend
/// on a domain crate, so the assertion lives in `agentic-pipeline`.
pub const DEFAULT_SUSPEND_TIMEOUT: Duration = Duration::from_secs(4 * 60 * 60); // 4h

/// The non-terminal statuses the driver loops' poll selects on.
///
/// **Coupled to `idx_agentic_runs_pending_global`**, the partial index that
/// makes that poll cheap (agentic-runtime's `migration::AddPendingGlobalRunsIndex`). Postgres only
/// uses a partial index when it can prove the query implies the index
/// predicate, so a status added or removed here without a matching *new*
/// migration silently drops the index and returns the poll to a full index scan
/// — 17ms per execution at ~13/second, which is the shape of the 2026-09-01
/// outage. A shipped migration cannot be edited, so the coupling is enforced by
/// agentic-runtime `migration`'s `pending_global_index_covers_every_polled_status` test.
pub const PENDING_GLOBAL_STATUSES: [&str; 6] = [
    "running",
    "delegating",
    "waiting_on_child",
    "waiting_on_children",
    "needs_resume",
    "shutdown",
];

/// How long a driver lease (`agentic_runs.driver_id` /
/// `driver_heartbeat_at`) is honored without a heartbeat before another
/// driver may steal it. The driving loop must heartbeat well inside this
/// window (Task 6 owns the ticker). Gates recovery selection so a periodic
/// loop cannot double-drive a run a live driver already owns.
pub const DRIVER_LEASE_TTL_SECS: i64 = 90;

/// The Postgres NOTIFY channel an append to `agentic_run_events` rings, with
/// the run id as its payload. agentic-runtime's event write rings it; the
/// orchestrator's router listens on it beside its task channel.
pub const RUN_EVENTS_CHANNEL: &str = "oxy_run_events";

/// What a LISTEN connection calls when a run id arrives on
/// [`RUN_EVENTS_CHANNEL`]. Implemented by agentic-runtime's `RemoteWakes`; a trait so the
/// listener, which is built before the runtime state exists, can be bound to
/// it late and tested against a stand-in.
pub trait RunEventWaker: Send + Sync {
    /// Ring the subscribers of `run_id`. `false` when none are parked here.
    fn wake_run(&self, run_id: &str) -> bool;
    /// Ring every subscriber: the listener reconnected and may have missed
    /// notifications, so each stream reads once to catch up.
    fn wake_all_runs(&self);
}

/// A run that has no active queue entry driving it forward.
#[derive(Debug, Clone)]
pub struct StuckRun {
    pub run_id: String,
    pub task_status: Option<String>,
    /// Owning workspace — used by recovery loops to look up the right
    /// cached `PlatformContext` before driving the run. Nil UUID for
    /// local serve mode (== `CLI_WORKSPACE_ID`).
    pub workspace_id: Uuid,
    /// What kind of work this run is (`compile`, `airway`, `workflow`, …).
    ///
    /// Carried so a driver can decline a run it is structurally unable to
    /// execute BEFORE acquiring the lease. Declining after the claim does not
    /// work: only the lease-holder can claim the row, so handing it back
    /// re-selects it in the same process while the live heartbeat excludes
    /// every other node.
    pub source_type: Option<String>,
    /// Whole seconds this run has been selectable with nobody taking it.
    ///
    /// Every selection that returns a `StuckRun` measures it with one SQL
    /// definition (the queue's `unclaimed_secs_sql`): the two a placement gate sits behind
    /// — `find_pending_global_runs` (the latency worker) and
    /// `find_stuck_runs` (the periodic stranded tick).
    ///
    /// The clock restarts at the LATEST of three moments, so that any sign of
    /// life postpones it rather than any sign of age advancing it:
    ///
    /// - the run row's `updated_at` (a status change — submit, `shutdown`,
    ///   `needs_resume`);
    /// - the newest `updated_at` among its `queued` Global queue rows (a
    ///   release, a reaper re-queue, a deferral — each is a node handing the
    ///   row back *now*, whatever the run's own age);
    /// - the instant a dead driver's lease lapsed (`driver_heartbeat_at` +
    ///   [`DRIVER_LEASE_TTL_SECS`]), since the run was not selectable before.
    ///
    /// A driver that prefers to leave a kind for another node reads this to
    /// tell "just arrived, the fleet will take it" from "nobody has taken this"
    /// — see `agentic_pipeline::recovery::may_drive`. Using the run's age alone
    /// would call an hour-old pipeline whose worker just died "unclaimed for an
    /// hour" and hand it to the deferring node in the same tick the fleet first
    /// sees it.
    pub unclaimed_secs: u64,
    /// The concurrency group the run is in (`agentic_runs.concurrency_key`
    /// and `concurrency_max`), or `None` when it is in none.
    pub concurrency: Option<crate::concurrency_group::ConcurrencyGroup>,
    /// Seconds since the run's earliest queued Global row became claimable
    /// (`available_at`); negative while that is still ahead, as for a delayed
    /// task. 0 when the selection has no queued row to read it from.
    pub available_for_secs: i64,
}
