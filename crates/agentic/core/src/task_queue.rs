//! [`TaskQueue`] and [`TaskStore`], the ports the orchestrator's queue is
//! reached through (domain AC1c).
//!
//! When the orchestrator splits into its queue and worker crates (AC1), the
//! queue tables (`agentic_task_queue`, `agentic_task_outcomes`) are the queue
//! crate's, and agentic-runtime and the worker crate sit beside it at T1, so
//! neither may depend on it. What they do to the queue is these two traits:
//!
//! - [`TaskQueue`], for code outside the queue that enqueues a task, looks at
//!   one, or cancels a run's queued tasks (agentic-runtime's schedules, queued
//!   starts and answers, `RunQueue`'s adapter, the run store);
//! - [`TaskStore`], for the worker side: the coordinator's outcome rows and
//!   its orphaned claims, and a decision commit's ownership-scoped terminal
//!   write.
//!
//! Generic over the handle (`Db`), as [`crate::run_ledger::RunLedger`] is, so
//! this crate names no database; the queue implements each for a connection
//! and for a transaction, since several callers enqueue inside their own.
//! Statuses are kernel enums; the adapter maps them to the strings stored
//! today, so nothing changes on disk.

use chrono::{DateTime, FixedOffset};

use crate::airconductor::{TaskScope, TerminalWrite};
use crate::delegation::{TaskPolicy, TaskSpec};

/// A queue row's status, as `agentic_task_queue.queue_status` stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QueueStatus {
    Queued,
    Claimed,
    Completed,
    Failed,
    Cancelled,
    Dead,
}

impl QueueStatus {
    /// Every status, in the order a row usually passes through them.
    pub const ALL: [QueueStatus; 6] = [
        QueueStatus::Queued,
        QueueStatus::Claimed,
        QueueStatus::Completed,
        QueueStatus::Failed,
        QueueStatus::Cancelled,
        QueueStatus::Dead,
    ];

    /// The stored string.
    pub fn as_str(self) -> &'static str {
        match self {
            QueueStatus::Queued => "queued",
            QueueStatus::Claimed => "claimed",
            QueueStatus::Completed => "completed",
            QueueStatus::Failed => "failed",
            QueueStatus::Cancelled => "cancelled",
            QueueStatus::Dead => "dead",
        }
    }

    /// The status a stored string names; `None` for any other string.
    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == stored)
    }

    /// `queued` or `claimed`: a driver has the task or is about to take it.
    pub fn is_live(self) -> bool {
        matches!(self, QueueStatus::Queued | QueueStatus::Claimed)
    }
}

/// A child's outcome, as `agentic_task_outcomes.status` stores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutcomeStatus {
    Done,
    Failed,
    Cancelled,
    TimedOut,
}

impl OutcomeStatus {
    /// Every status.
    pub const ALL: [OutcomeStatus; 4] = [
        OutcomeStatus::Done,
        OutcomeStatus::Failed,
        OutcomeStatus::Cancelled,
        OutcomeStatus::TimedOut,
    ];

    /// The stored string.
    pub fn as_str(self) -> &'static str {
        match self {
            OutcomeStatus::Done => "done",
            OutcomeStatus::Failed => "failed",
            OutcomeStatus::Cancelled => "cancelled",
            OutcomeStatus::TimedOut => "timed_out",
        }
    }

    /// The status a stored string names; `None` for any other string.
    pub fn parse(stored: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.as_str() == stored)
    }
}

/// A task to put on the queue.
#[derive(Debug, Clone, Copy)]
pub struct NewTask<'a> {
    pub task_id: &'a str,
    pub run_id: &'a str,
    pub parent_task_id: Option<&'a str>,
    pub spec: &'a TaskSpec,
    /// The retry policy; `None` means a failure is terminal.
    pub policy: Option<&'a TaskPolicy>,
    pub scope: TaskScope,
    /// `None`: claimable now. `Some(t)`: not before `t`.
    pub available_at: Option<DateTime<FixedOffset>>,
}

/// The longest stored [`DedupeKey`] the queue accepts, in bytes. Keys are
/// ids, not content; the cap keeps one well inside a btree index entry.
pub const MAX_DEDUPE_KEY_LEN: usize = 512;

/// A dedupe key: at most one **live** (`queued` or `claimed`) task holds a
/// given key, so a retried enqueue of the same logical work joins the task
/// already in flight instead of running it twice (gap G10).
///
/// **Namespaced by construction.** The stored key starts with the spec's
/// kind (the stored `type` tag, and the inner kind of a `custom` task), so
/// two features cannot collide however they spell their parts; the caller
/// adds what scopes the work, the tenant first where it matters
/// (`[workspace_id, user_id]`). Each part is escaped, so `["a:b", "c"]` and
/// `["a", "b:c"]` are different keys.
///
/// **A finished task frees its key.** The uniqueness holds over live rows
/// only: once the task is `completed`, `failed`, `cancelled` or `dead`, the
/// same key queues a new task. Finished work asked for again is new work (the
/// state it acts on may have changed since), and retention purges terminal
/// rows after days, so a key held past the end would not be a promise the
/// queue could keep. Work that must run once ever needs a deterministic task
/// id, not a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupeKey {
    namespace: String,
    stored: String,
}

impl DedupeKey {
    /// The key for `spec`'s kind, scoped by `parts` in order.
    pub fn for_spec(spec: &TaskSpec, parts: &[&str]) -> Self {
        let namespace = Self::namespace_of(spec);
        let mut stored = namespace.clone();
        for part in parts {
            stored.push(':');
            stored.push_str(&escape_part(part));
        }
        Self { namespace, stored }
    }

    /// The string the queue stores (`agentic_task_queue.dedupe_key`).
    pub fn as_str(&self) -> &str {
        &self.stored
    }

    /// What every key built with this key's parts and at least one more
    /// starts with: the stored key and the separator. Parts are escaped, so
    /// no key with other parts can start with it.
    pub fn child_prefix(&self) -> String {
        format!("{}:", self.stored)
    }

    /// Whether this key was built for `spec`'s kind. The queue refuses a key
    /// built for another kind, which is what keeps the namespaces apart.
    pub fn belongs_to(&self, spec: &TaskSpec) -> bool {
        self.namespace == Self::namespace_of(spec)
    }

    /// Why a queue refuses this key for a task of `spec`'s kind, or `None`
    /// when it is acceptable: it was built for another kind, or it is longer
    /// than [`MAX_DEDUPE_KEY_LEN`]. Every queue and port checks with this, so
    /// the rule lives once.
    pub fn refusal(&self, spec: &TaskSpec) -> Option<String> {
        if !self.belongs_to(spec) {
            return Some(format!(
                "dedupe key {:?} was built for another kind",
                self.as_str()
            ));
        }
        if self.as_str().len() > MAX_DEDUPE_KEY_LEN {
            return Some(format!("dedupe key longer than {MAX_DEDUPE_KEY_LEN} bytes"));
        }
        None
    }

    fn namespace_of(spec: &TaskSpec) -> String {
        match spec {
            TaskSpec::Custom { kind, .. } => {
                format!("{}/{}", spec.kind().as_str(), escape_part(kind))
            }
            _ => spec.kind().as_str().to_string(),
        }
    }
}

/// `%`, `:` and `/` percent-encoded, so a part never reads as a separator.
fn escape_part(part: &str) -> String {
    part.replace('%', "%25")
        .replace(':', "%3A")
        .replace('/', "%2F")
}

/// What an enqueue with a [`DedupeKey`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum Enqueued {
    /// This call queued the task.
    Queued,
    /// A live task already held the key; nothing was queued. The caller drops
    /// whatever it wrote for its own task (its run row) and may follow this
    /// one instead.
    Joined { task_id: String, run_id: String },
}

/// A queue row, as much of it as a caller outside the queue reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueEntry {
    pub task_id: String,
    pub run_id: String,
    pub parent_task_id: Option<String>,
    pub status: QueueStatus,
    pub worker_id: Option<String>,
    /// [`TaskScope::Scoped`] when a co-located coordinator owns the tree
    /// (`scope_owned`).
    pub scope: TaskScope,
    /// How many times the task has been claimed: the retry budget the claim
    /// spends toward its `max_claims` (`claim_count`).
    pub claim_count: i32,
}

/// An ownership-scoped terminal write: the status lands only while
/// `worker_id` (and `claim_epoch`, when given) still holds the row.
#[derive(Debug, Clone, Copy)]
pub struct OwnedTerminal<'a> {
    pub task_id: &'a str,
    pub worker_id: &'a str,
    pub claim_epoch: Option<i64>,
    pub status: QueueStatus,
}

/// A child's outcome to record for its parent.
#[derive(Debug, Clone, Copy)]
pub struct ChildOutcome<'a> {
    pub child_task_id: &'a str,
    pub parent_task_id: &'a str,
    pub status: OutcomeStatus,
    /// The answer for a child that finished, the error for one that did not.
    pub answer: Option<&'a str>,
}

/// A recorded child outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutcomeRecord {
    pub child_id: String,
    pub parent_id: String,
    pub status: OutcomeStatus,
    pub answer: Option<String>,
}

/// A queue read or write that failed. The caller retries, logs or fails on
/// it; the adapter's own error (a `sea_orm::DbErr` today) is the source.
#[derive(Debug, thiserror::Error)]
#[error("task queue, task {task_id}: {source}")]
pub struct QueueError {
    pub task_id: String,
    #[source]
    pub source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

impl QueueError {
    pub fn new(
        task_id: &str,
        source: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        Self {
            task_id: task_id.to_string(),
            source: source.into(),
        }
    }
}

/// Enqueue a task, look at one, or cancel a run's queued tasks, on handle
/// `Db`.
#[async_trait::async_trait]
pub trait TaskQueue<Db: Sync>: Send + Sync {
    /// Put `task` on the queue. Nothing is visible until `Db` commits, when it
    /// is a transaction.
    async fn enqueue(&self, db: &Db, task: NewTask<'_>) -> Result<(), QueueError>;

    /// Put `task` on the queue unless a live task already holds `key`, in
    /// which case nothing is queued and that task is named
    /// ([`Enqueued::Joined`]). The check holds across processes: two
    /// concurrent calls with one key queue one task. A key built for another
    /// kind than `task.spec`'s is refused. No default: one that ignored the
    /// key would run the work twice.
    async fn enqueue_once(
        &self,
        db: &Db,
        task: NewTask<'_>,
        key: &DedupeKey,
    ) -> Result<Enqueued, QueueError>;

    /// How many live (`queued` or `claimed`) tasks hold a key that `scope`
    /// is a prefix of, by whole parts: built with `scope`'s parts and more
    /// (`DedupeKey::for_spec(spec, &[a, b])` is under `[a]`, not `["a:b"]`'s
    /// parent, since parts are escaped). What a caller caps its own live work
    /// with (the app function tasks' per-environment cap). No default: one
    /// that answered 0 would lift the cap unseen.
    async fn count_live_under(&self, db: &Db, scope: &DedupeKey) -> Result<u64, QueueError>;

    /// The task's queue row, if it has one.
    async fn entry(&self, db: &Db, task_id: &str) -> Result<Option<QueueEntry>, QueueError>;

    /// Cancel every `queued` or `claimed` task in the run's tree. The rows
    /// cancelled.
    async fn cancel_for_run(&self, db: &Db, run_id: &str) -> Result<u64, QueueError>;
}

/// The worker side's queue writes and reads, on handle `Db`.
#[async_trait::async_trait]
pub trait TaskStore<Db: Sync>: Send + Sync {
    /// Stamp a terminal status on a task this worker still holds.
    async fn set_terminal_status_owned(
        &self,
        db: &Db,
        write: OwnedTerminal<'_>,
    ) -> Result<TerminalWrite, QueueError>;

    /// Fail this process's claim on a task its coordinator could not resume.
    /// The rows written.
    async fn fail_orphaned_claim(&self, db: &Db, task_id: &str) -> Result<u64, QueueError>;

    /// Every recorded outcome of a parent's children.
    async fn outcomes_for_parent(
        &self,
        db: &Db,
        parent_task_id: &str,
    ) -> Result<Vec<OutcomeRecord>, QueueError>;

    /// Record a child's outcome for its parent: an upsert, so a retry or a
    /// recovery records it once.
    async fn record_outcome(&self, db: &Db, outcome: ChildOutcome<'_>) -> Result<(), QueueError>;

    /// Set a task's status **whoever holds it**. Only for a writer that holds
    /// no claim on the task (a decision committed outside the durable queue);
    /// a writer that holds one uses [`TaskStore::set_terminal_status_owned`],
    /// so a peer's live claim is never stamped.
    async fn set_status_unowned(
        &self,
        db: &Db,
        task_id: &str,
        status: QueueStatus,
    ) -> Result<(), QueueError>;
}

#[cfg(test)]
#[path = "task_queue_tests.rs"]
mod tests;
