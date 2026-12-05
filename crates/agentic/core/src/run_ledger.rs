//! [`RunLedger`], the port the orchestrator drives a run's record through
//! (domain AC0b, decision B).
//!
//! The orchestrator moves out of agentic-runtime into its own infrastructure
//! crate (AC1). agentic-runtime keeps the run's record: the `agentic_runs` row,
//! its event log, its suspension and the in-process wake-ups a run stream parks
//! on. So the orchestrator may not name any of that. What it does to a run's
//! record is this trait, and agentic-runtime's `DurableRunLedger` is its one
//! adapter, a thin delegation to the functions the orchestrator calls today.
//!
//! Generic over the handle (`Db`), as [`crate::run_store::RunStore`] and
//! [`crate::run_queue::RunQueue`] are, so this crate names no database. The
//! adapter implements it for a connection now; the orchestrator's writes that
//! share a transaction with the queue get an implementation for a transaction
//! in the PR that moves them.
//!
//! [`RunWakes`] is the other half: the in-process wake-ups and status cache,
//! which act on one process's memory rather than the record (domain AC1b).
//!
//! [`RunStatus`] lives here too: it is what the orchestrator records in the
//! in-process status cache, and agentic-runtime re-exports it at its old path
//! (`agentic_runtime::state::RunStatus`).

use serde_json::Value;

use crate::HumanInputQuestion;
use crate::human_input::SuspendedRunData;

/// Current state of a pipeline run, as the in-process status cache holds it.
#[derive(Debug, Clone)]
pub enum RunStatus {
    Running,
    Suspended { questions: Vec<HumanInputQuestion> },
    Done,
    Failed(String),
    Cancelled,
}

impl RunStatus {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            RunStatus::Done | RunStatus::Failed(_) | RunStatus::Cancelled
        )
    }
}

/// A run row, as much of it as the orchestrator reads.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerRun {
    pub id: String,
    pub parent_run_id: Option<String>,
    pub task_status: Option<String>,
    pub task_metadata: Option<Value>,
    pub attempt: i32,
    /// Which renderer and domain the run is (`analytics`, `workflow`, …).
    pub source_type: Option<String>,
    /// What the run was asked.
    pub question: String,
    /// The run's `metadata` JSON (its trigger, environment, runtime, …).
    pub metadata: Option<Value>,
}

/// A run's open suspension: when it began, and its checkpoint (`None` when the
/// stored checkpoint does not parse).
#[derive(Debug, Clone)]
pub struct LedgerSuspension {
    pub started_at: chrono::DateTime<chrono::FixedOffset>,
    pub resume_data: Option<SuspendedRunData>,
}

/// One event to append to a run's log.
#[derive(Debug, Clone, Copy)]
pub struct LedgerEvent<'a> {
    pub run_id: &'a str,
    pub seq: i64,
    pub event_type: &'a str,
    pub payload: &'a Value,
    pub attempt: i32,
}

/// Events the caller numbered, to append to one run's log in one write.
#[derive(Debug, Clone, Copy)]
pub struct LedgerEventBatch<'a> {
    pub run_id: &'a str,
    /// `(seq, event_type, payload)`, in the order they were emitted.
    pub events: &'a [(i64, String, Value)],
    pub attempt: i32,
}

/// A status transition and what is written with it, in one statement.
#[derive(Debug, Clone, Default)]
pub struct Transition<'a> {
    pub task_status: &'a str,
    pub task_metadata: Option<Value>,
    pub answer: Option<&'a str>,
    pub error_message: Option<&'a str>,
}

/// A suspension to record: the run's new status and merged task metadata, and
/// the checkpoint it resumes from, written together.
#[derive(Debug, Clone)]
pub struct LedgerSuspend<'a> {
    pub run_id: &'a str,
    pub task_status: &'a str,
    pub task_metadata: Option<Value>,
    pub prompt: &'a str,
    pub suggestions: &'a [String],
    pub resume_data: &'a SuspendedRunData,
}

/// A delegated child's run row, created under its parent.
#[derive(Debug, Clone)]
pub struct LedgerChildRun<'a> {
    pub child_run_id: &'a str,
    pub parent_run_id: &'a str,
    pub question: &'a str,
    pub source_type: &'a str,
    pub attempt: i32,
    pub task_metadata: Option<Value>,
}

/// A record the ledger could not read or write. The orchestrator retries,
/// logs or fails on it; it never branches on the store's own error.
#[derive(Debug, thiserror::Error)]
#[error("run ledger, run {run_id}: {source}")]
pub struct LedgerError {
    pub run_id: String,
    #[source]
    pub source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

impl LedgerError {
    pub fn new(
        run_id: &str,
        source: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        Self {
            run_id: run_id.to_string(),
            source: source.into(),
        }
    }
}

/// What the orchestrator does to a run's record, on handle `Db`.
#[async_trait::async_trait]
pub trait RunLedger<Db: Sync>: Send + Sync {
    /// The run row, if there is one.
    async fn run(&self, db: &Db, run_id: &str) -> Result<Option<LedgerRun>, LedgerError>;

    /// The root and every run under it.
    async fn task_tree(&self, db: &Db, root_run_id: &str) -> Result<Vec<LedgerRun>, LedgerError>;

    /// The highest event `seq` written for the run, `0` for none.
    async fn max_event_seq(&self, db: &Db, run_id: &str) -> Result<i64, LedgerError>;

    /// The run's open suspension, if it has one.
    async fn suspension(
        &self,
        db: &Db,
        run_id: &str,
    ) -> Result<Option<LedgerSuspension>, LedgerError>;

    /// Append one event to the run's log, ringing the run's streams.
    async fn append_event(&self, db: &Db, event: LedgerEvent<'_>) -> Result<(), LedgerError>;

    /// Append `batch.events` to one run's log in a single write that rings the
    /// run's streams once, rather than once per event. Nothing is written for
    /// no events. A row whose `seq` the log already holds is skipped, so after
    /// an error the caller may write the same rows again.
    async fn append_event_batch(
        &self,
        db: &Db,
        batch: LedgerEventBatch<'_>,
    ) -> Result<(), LedgerError>;

    /// Move the run to `to.task_status`, writing the rest of `to` with it.
    async fn transition(
        &self,
        db: &Db,
        run_id: &str,
        to: Transition<'_>,
    ) -> Result<(), LedgerError>;

    /// Set the run's status, replacing its task metadata when one is given.
    async fn set_status(
        &self,
        db: &Db,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError>;

    /// Set the run's status, merging `task_metadata` into what is stored.
    async fn set_status_merging_metadata(
        &self,
        db: &Db,
        run_id: &str,
        task_status: &str,
        task_metadata: Option<Value>,
    ) -> Result<(), LedgerError>;

    /// The run is done with `answer`; `metadata_patch` is merged into its
    /// metadata.
    async fn mark_done(
        &self,
        db: &Db,
        run_id: &str,
        answer: &str,
        metadata_patch: Option<Value>,
    ) -> Result<(), LedgerError>;

    /// The run failed with `error`.
    async fn mark_failed(&self, db: &Db, run_id: &str, error: &str) -> Result<(), LedgerError>;

    /// Record a suspension: the status and merged metadata, and the
    /// checkpoint, in one transaction.
    async fn suspend(&self, db: &Db, suspend: LedgerSuspend<'_>) -> Result<(), LedgerError>;

    /// Create a delegated child's run row under its parent, in the parent's
    /// workspace.
    async fn insert_child(&self, db: &Db, child: LedgerChildRun<'_>) -> Result<(), LedgerError>;

    /// The highest delegation counter any run under `root_run_id` carries, so a
    /// new child id cannot collide with one an earlier attempt created.
    async fn max_child_counter(&self, db: &Db, root_run_id: &str) -> Result<u64, LedgerError>;

    /// The **root** run that owns `task_id` (itself for a root task, the
    /// prefix for a `<root>.<n>` descendant); `None` when no run row owns it.
    async fn owning_root(&self, db: &Db, task_id: &str) -> Result<Option<String>, LedgerError>;

    /// Fail the root run and its non-terminal descendants with `error`, unless
    /// a fresh driver lease or a live queue entry in its tree still holds it,
    /// re-checked in the same statement. `true` when the root was failed, and
    /// its streams were then woken.
    async fn fail_unheld_tree(
        &self,
        db: &Db,
        root_run_id: &str,
        error: &str,
    ) -> Result<bool, LedgerError>;
}

/// How a delegated child's run row ends, inside a transaction the orchestrator
/// holds with its own queue write.
#[derive(Debug, Clone, Copy)]
pub struct LedgerChildEnd<'a> {
    pub run_id: &'a str,
    /// `done`, `failed`, `cancelled` or `timed_out`.
    pub task_status: &'a str,
    /// Written for a child that finished; `None` leaves the column as it is.
    pub answer: Option<&'a str>,
    /// Written for a child that did not; `None` leaves the column as it is.
    pub error_message: Option<&'a str>,
}

/// A run's terminal write: its status, and its answer or error when given
/// (`None` leaves the column as it is).
#[derive(Debug, Clone, Copy)]
pub struct LedgerTerminal<'a> {
    pub run_id: &'a str,
    pub task_status: &'a str,
    pub answer: Option<&'a str>,
    pub error: Option<&'a str>,
}

/// Events to append to a run's log, after the last one it has.
#[derive(Debug, Clone, Copy)]
pub struct LedgerEvents<'a> {
    pub run_id: &'a str,
    /// `(event_type, payload)` pairs, in order.
    pub events: &'a [(String, Value)],
    pub attempt: i32,
}

/// The run-record writes that join a transaction `Tx` the orchestrator holds
/// with its own queue write, so the two commit together (domain AC1b).
///
/// Apart from [`RunLedger`] because those methods run on a connection; these
/// run on the caller's transaction, which the caller opens and commits.
#[async_trait::async_trait]
pub trait RunLedgerTx<Tx: Sync>: Send + Sync {
    /// End a delegated child's run row: its status, and its answer or error.
    async fn complete_child(&self, tx: &Tx, end: LedgerChildEnd<'_>) -> Result<(), LedgerError>;

    /// Fail the run and every non-terminal run in its tree with `error`, and
    /// wake their streams once the caller commits. A child that already
    /// finished keeps its own outcome.
    async fn fail_tree(&self, tx: &Tx, run_id: &str, error: &str) -> Result<(), LedgerError>;

    /// Write the run's terminal status (and its answer or error), and wake its
    /// streams once the caller commits.
    async fn set_terminal(&self, tx: &Tx, end: LedgerTerminal<'_>) -> Result<(), LedgerError>;

    /// Append `events` to the run's log after the highest `seq` it has, in one
    /// insert that also wakes the run's streams once the caller commits.
    /// Nothing is written for no events.
    async fn append_events(&self, tx: &Tx, events: LedgerEvents<'_>) -> Result<(), LedgerError>;
}

/// What the orchestrator tells this process about a run: the wake-ups its
/// streams park on and the in-process status cache.
///
/// Split from [`RunLedger`] (domain AC1b): the ledger is the run's record on
/// the handle and holds no state of its own, while these four act on one
/// process's memory. agentic-runtime implements each once, over the record and
/// over its `RuntimeState`.
pub trait RunWakes: Send + Sync {
    /// Wake whatever in this process streams the run.
    fn notify(&self, run_id: &str);

    /// Start waking this process's streams of the run.
    fn register_notifier(&self, run_id: &str);

    /// Stop waking this process's streams of the run.
    fn deregister_notifier(&self, run_id: &str);

    /// Record the run's status in the in-process cache.
    fn record_status(&self, run_id: &str, status: RunStatus);

    /// The run's status in the in-process cache, if this process recorded one.
    fn recorded_status(&self, run_id: &str) -> Option<RunStatus>;
}

#[cfg(test)]
#[path = "run_ledger_tests.rs"]
mod tests;
