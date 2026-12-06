//! [`RunObservers`]: what the host is told when a root run ends or stops to
//! ask the person something (domain AC0b), and when a run's task has written
//! a workspace's lake ([`LakeWriteObserver`]).
//!
//! In the kernel since domain AC1b: the orchestrator calls them and the host
//! implements them, and neither may name the other once the orchestrator
//! leaves agentic-runtime. agentic-runtime re-exports them at
//! `agentic_runtime::lifecycle::run_observers`.
//!
//! A root run fails terminally in a handful of places (the coordinator after
//! its retry check, a root timeout, a recovery retirement, a dead letter),
//! finishes in one (`handle_done`) and stops for input in one
//! (`handle_suspended`). The host wants to tell somebody when it happens, and
//! the runtime cannot know who: it holds no users, orgs or inboxes. So the host
//! hands one [`RunObservers`] to every `agentic_runtime::state::RuntimeState` it
//! builds, and the free failure paths (the reaper's dead letter, recovery's
//! retirement) take it explicitly.
//!
//! Required, never installed: these used to be process-wide `OnceLock`s that
//! made every call a silent no-op until someone installed them. A state built
//! without the host's observers now says so at the call site with
//! [`RunObservers::none`], which tests, the CLI and a drivers set that never
//! runs anything use.
//!
//! Each run observer is handed the run id only and reads the row itself, so it
//! decides what counts (a cancel written as `failed`, a preview run, a child,
//! which domain, whether anyone asked) from the same record every writer left.
//! The lake-write observer is the exception: the domain that ran the task
//! hands it what the task wrote, which no row records.
//! Calls are awaited rather than spawned: the observers only record and queue
//! (the host's delivery is a durable task), and a spawn would be lost with the
//! pod between the terminal write and the record.

use std::sync::Arc;

use async_trait::async_trait;
use uuid::Uuid;

/// What the host does when a root run has failed with no retry coming.
#[async_trait]
pub trait RunFailureObserver: Send + Sync {
    /// Called after the run's terminal status is committed. Must not fail
    /// the caller: whatever goes wrong is the observer's to log.
    async fn root_run_failed(&self, run_id: &str);
}

/// What the host does when a root run has finished with an answer.
#[async_trait]
pub trait RunDoneObserver: Send + Sync {
    /// Called after the run's `done` status is committed. Must not fail the
    /// caller: whatever goes wrong is the observer's to log.
    async fn root_run_done(&self, run_id: &str);
}

/// What the host does when a root run has stopped for the person's input.
#[async_trait]
pub trait RunSuspendedObserver: Send + Sync {
    /// Called after the run's `awaiting_input` status and its suspension are
    /// committed. A run can stop to ask more than once; each is a call. Must
    /// not fail the caller: whatever goes wrong is the observer's to log.
    async fn root_run_suspended(&self, run_id: &str);
}

/// What a task wrote to a workspace's lake, as the domain that ran it knows
/// it once its writes committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LakeWritten {
    /// These tables, each `(schema, table)` as the domain named it.
    Tables(Vec<(String, String)>),
    /// Some tables of this schema; which ones is not known.
    Schema(String),
    /// Some tables, of any schema.
    Anywhere,
}

/// One task's write to a workspace's lake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LakeWrite {
    /// The workspace whose lake it wrote.
    pub workspace_id: Uuid,
    /// The domain that wrote it (`"airway"`), for the host's telemetry.
    pub writer: &'static str,
    pub written: LakeWritten,
}

/// What the host does when a task has written a workspace's lake: tell
/// whatever keeps what was read from it (the custom-app read plane's
/// fan-out). Called by the domain that ran the task, root or child, after its
/// writes committed.
#[async_trait]
pub trait LakeWriteObserver: Send + Sync {
    /// Must not fail the caller: whatever goes wrong is the observer's to
    /// log.
    async fn lake_written(&self, write: LakeWrite);
}

/// The run observers, together, as the host builds them.
#[derive(Clone)]
pub struct RunObservers {
    done: Arc<dyn RunDoneObserver>,
    failed: Arc<dyn RunFailureObserver>,
    suspended: Arc<dyn RunSuspendedObserver>,
    lake_writes: Arc<dyn LakeWriteObserver>,
}

impl RunObservers {
    pub fn new(
        done: Arc<dyn RunDoneObserver>,
        failed: Arc<dyn RunFailureObserver>,
        suspended: Arc<dyn RunSuspendedObserver>,
        lake_writes: Arc<dyn LakeWriteObserver>,
    ) -> Self {
        Self {
            done,
            failed,
            suspended,
            lake_writes,
        }
    }

    /// Observers that tell nobody, for a caller with no host to tell: tests,
    /// the CLI, and a drivers set that never runs anything. Named so the
    /// choice is visible where it is made.
    pub fn none() -> Self {
        let nobody = Arc::new(Nobody);
        Self::new(nobody.clone(), nobody.clone(), nobody.clone(), nobody)
    }

    /// Who is told what a run's tasks wrote to a lake: what a domain that
    /// writes one is handed when its task is built.
    pub fn lake_writes(&self) -> Arc<dyn LakeWriteObserver> {
        Arc::clone(&self.lake_writes)
    }

    /// Root run `run_id` failed for good; its terminal status is committed.
    pub async fn root_run_failed(&self, run_id: &str) {
        self.failed.root_run_failed(run_id).await;
    }

    /// Root run `run_id` is done; its `done` status is committed.
    pub async fn root_run_done(&self, run_id: &str) {
        self.done.root_run_done(run_id).await;
    }

    /// Root run `run_id` is waiting on the person; its suspension is committed.
    pub async fn root_run_suspended(&self, run_id: &str) {
        self.suspended.root_run_suspended(run_id).await;
    }
}

impl std::fmt::Debug for RunObservers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RunObservers")
    }
}

/// The observer of [`RunObservers::none`].
struct Nobody;

#[async_trait]
impl RunFailureObserver for Nobody {
    async fn root_run_failed(&self, _run_id: &str) {}
}

#[async_trait]
impl RunDoneObserver for Nobody {
    async fn root_run_done(&self, _run_id: &str) {}
}

#[async_trait]
impl RunSuspendedObserver for Nobody {
    async fn root_run_suspended(&self, _run_id: &str) {}
}

#[async_trait]
impl LakeWriteObserver for Nobody {
    async fn lake_written(&self, _write: LakeWrite) {}
}
