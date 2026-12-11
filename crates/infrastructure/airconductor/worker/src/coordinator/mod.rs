//! Coordinator: manages a task tree, routes outcomes, spawns child tasks.
//!
//! The coordinator is the central orchestration point. It receives
//! [`agentic_core::transport::WorkerMessage`]s from the transport and decides
//! what to do:
//!
//! - **Events** are persisted to the DB and forwarded to SSE subscribers.
//!   Child task events are also injected into the parent's event stream.
//! - **Outcomes** trigger the appropriate next action: mark done, resume
//!   parent, wait for human input, or spawn a child task for delegation.
//!
//! Implementation is split across sibling modules by concern:
//! - [`recovery`]: rebuilding the task tree from persisted state on restart.
//! - [`run_loop`]: the main select-loop and suspend-timeout enforcement.
//! - [`event_burst`]: worker events, written a burst at a time, one insert per run.
//! - [`outcomes`]: handlers for `TaskOutcome` variants.
//! - [`fanout`]: per-parent child-result accumulation and resume logic.
//! - [`suspension`]: handlers for `Suspended` outcomes and human answers.
//! - [`events`]: delegation event emitters and task-status persistence.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use agentic_core::delegation::{FanoutFailurePolicy, TaskAssignment, TaskOutcome, TaskSpec};
use agentic_core::transport::{CoordinatorTransport, WorkerMessage};
use sea_orm::DatabaseConnection;
use tokio::sync::mpsc;

pub use run_record::CoordinatorPorts;

mod child_end;
mod child_guard;
mod event_burst;
pub mod events;
pub mod fanout;
pub mod outcomes;
pub mod policy;
pub mod recovery;
mod recovery_status;
pub mod run_loop;
mod run_record;
pub mod suspension;
mod terminal_write;

pub use policy::{
    CompletionAction, CompletionContext, CompletionPolicy, DefaultCompletionPolicy,
    DefaultDelegationResolver, DelegationResolver, ParentResume, ResumeContext,
};
pub use recovery::PendingResume;

// ── Defaults ────────────────────────────────────────────────────────────────

pub use agentic_core::airconductor::DEFAULT_SUSPEND_TIMEOUT;
const DEFAULT_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);

// ── TaskNode ────────────────────────────────────────────────────────────────

#[derive(Debug)]
pub(super) struct TaskNode {
    pub(super) run_id: String,
    pub(super) parent_task_id: Option<String>,
    pub(super) status: TaskStatus,
    /// Stored when the task suspends for delegation, consumed on resume.
    pub(super) suspend_data: Option<agentic_core::human_input::SuspendedRunData>,
    /// Event sequence counter for the run.
    pub(super) next_seq: i64,
    /// When the task entered a suspended state (for timeout enforcement).
    pub(super) suspended_at: Option<tokio::time::Instant>,
    /// The TaskSpec this child task was assigned. Names the task's kind and
    /// step in logs and `task_failed`.
    pub(super) original_spec: Option<TaskSpec>,
    /// Set on children that represent one iteration of a
    /// `loop_sequential` step's fan-out. The coordinator reads this
    /// in `record_child_result` to emit per-iteration progress
    /// events as each child lands. Populated at suspension time
    /// from the DelegationItem.context the decider builds.
    pub(super) loop_iteration: Option<LoopIterationMeta>,
}

/// Iteration identity for a loop-sequential fan-out child.
///
/// `step_name` is the *parent* loop step's name as it appears in the
/// automation YAML (e.g. `"iterate_stores"`); `index` is the 0-based
/// position in the loop's `values:` array. Together they uniquely
/// identify one iteration so the FE's `LoopProgressBar` can flip the
/// right cell when a `subrun_step_iteration_completed` event
/// arrives.
#[derive(Debug, Clone)]
pub(super) struct LoopIterationMeta {
    pub(super) step_name: String,
    pub(super) index: usize,
}

#[derive(Debug)]
pub(super) enum TaskStatus {
    Running,
    SuspendedHuman,
    WaitingOnChildren {
        child_task_ids: Vec<String>,
        completed: HashMap<String, ChildResult>,
        failure_policy: FanoutFailurePolicy,
    },
    Done,
    Failed,
}

/// Result of a completed child task in a fan-out.
#[derive(Debug, Clone)]
pub(super) enum ChildResult {
    Done(String),
    Failed(String),
}

// ── Coordinator ─────────────────────────────────────────────────────────────

/// Manages a tree of tasks, routing outcomes between parents and children.
pub struct Coordinator {
    pub(super) db: DatabaseConnection,
    /// The run record and this process's wake-ups, as ports (domain AC1b).
    pub(super) record: CoordinatorPorts,
    pub(super) transport: Arc<dyn CoordinatorTransport>,
    pub(super) tasks: HashMap<String, TaskNode>,
    /// Counter for generating child task IDs.
    pub(super) child_counter: u64,
    /// Recovery attempt number (from DB). 0 = original run, incremented on
    /// each recovery. Used in child ID generation to avoid PK collisions.
    pub(super) attempt: i32,
    /// Channel for receiving human answers from the HTTP layer.
    /// Maps run_id → receiver.
    pub(super) answer_rxs: HashMap<String, mpsc::Receiver<String>>,
    /// How long a task can stay suspended before being auto-failed.
    pub(super) suspend_timeout: Duration,
    /// How long to wait for late events during the drain phase.
    pub(super) drain_timeout: Duration,
    /// Policy invoked on every `Done` outcome to decide whether to
    /// finalize, defer, or chain into a follow-up task. Defaults to
    /// [`DefaultCompletionPolicy`] (always finalize); production
    /// callers that need the workflow-continue chain semantics pass
    /// `agentic_automation::AutomationCompletionPolicy` via
    /// [`Self::with_completion_policy`].
    pub(super) completion_policy: Arc<dyn CompletionPolicy>,
    /// Resolver invoked when a worker suspends with a
    /// `DelegationTarget` and the coordinator needs to translate
    /// that wire-level triple into a concrete `TaskSpec`. Defaults
    /// to [`DefaultDelegationResolver`] (generic Agent + basic
    /// Automation mapping); production callers pass
    /// `agentic_automation::AutomationDelegationResolver` via
    /// [`Self::with_delegation_resolver`] to get the body/step
    /// routing the automation domain needs.
    pub(super) delegation_resolver: Arc<dyn DelegationResolver>,
    /// Stop driving once the root is parked on a person — see
    /// [`Self::ending_at_root_human_input`]. Off by default.
    pub(super) ends_at_root_human_input: bool,
    /// Tasks whose human-input suspension could not be written. A root among
    /// them is never left parked: nothing on record would say where it is.
    pub(super) unrecorded_suspensions: std::collections::HashSet<String>,
    /// The root, once the loop stopped because it is parked on a person.
    pub(super) parked_root: Option<String>,
    /// A message the last event burst took off the transport and did not
    /// handle: the loop's next message, ahead of the transport.
    pub(super) held: Option<WorkerMessage>,
}

impl Coordinator {
    pub fn new(
        db: DatabaseConnection,
        ports: CoordinatorPorts,
        transport: Arc<dyn CoordinatorTransport>,
    ) -> Self {
        Self {
            db,
            record: ports,
            transport,
            tasks: HashMap::new(),
            child_counter: 0,
            attempt: 0,
            answer_rxs: HashMap::new(),
            suspend_timeout: DEFAULT_SUSPEND_TIMEOUT,
            drain_timeout: DEFAULT_DRAIN_TIMEOUT,
            completion_policy: Arc::new(DefaultCompletionPolicy),
            delegation_resolver: Arc::new(DefaultDelegationResolver),
            ends_at_root_human_input: false,
            unrecorded_suspensions: Default::default(),
            parked_root: None,
            held: None,
        }
    }

    /// Stop driving once the root is suspended for human input, its suspension
    /// is on record, and nothing else in the tree is running.
    ///
    /// For a coordinator whose root came off the queue. Such a root has no
    /// in-process answer channel to wait on — whoever answers it may be on any
    /// pod — so waiting is a driver lease, a heartbeat and a cancel poll held
    /// for as long as the process lives. The caller ends the root's claim and
    /// lease once [`Self::run`] returns and [`Self::parked_root`] names it; an
    /// answer continues the run from its checkpoint, not in this coordinator.
    ///
    /// Not for a coordinator a request drives: its answer channel is live and
    /// an answer resumes it in place.
    pub fn ending_at_root_human_input(mut self) -> Self {
        self.ends_at_root_human_input = true;
        self
    }

    /// The root, when [`Self::run`] returned because it is parked on a person
    /// ([`Self::ending_at_root_human_input`]). `None` when it returned because
    /// every task is terminal, or the transport closed.
    pub fn parked_root(&self) -> Option<&str> {
        self.parked_root.as_deref()
    }

    /// Set the timeout for suspended tasks (human input or delegation).
    pub fn with_suspend_timeout(mut self, timeout: Duration) -> Self {
        self.suspend_timeout = timeout;
        self
    }

    /// Set the timeout for draining late events after the main loop exits.
    pub fn with_drain_timeout(mut self, timeout: Duration) -> Self {
        self.drain_timeout = timeout;
        self
    }

    /// Replace the default no-op completion policy with a domain-aware
    /// one. Production callers that have the automation domain in scope
    /// should pass `agentic_automation::AutomationCompletionPolicy` here so
    /// `workflow_continue` chain semantics work; tests and pure
    /// non-automation runs can leave the default in place.
    pub fn with_completion_policy(mut self, policy: Arc<dyn CompletionPolicy>) -> Self {
        self.completion_policy = policy;
        self
    }

    /// Replace the default delegation resolver with a domain-aware
    /// one. Production callers that have the automation domain in
    /// scope should pass `agentic_automation::AutomationDelegationResolver`
    /// here so loop iterations and single-step delegations are
    /// routed to the right `TaskSpec` variant; tests and pure
    /// non-automation runs can leave the default in place.
    pub fn with_delegation_resolver(mut self, resolver: Arc<dyn DelegationResolver>) -> Self {
        self.delegation_resolver = resolver;
        self
    }

    /// Register a human-answer channel for a run (called by the HTTP layer).
    pub fn register_answer_channel(&mut self, run_id: String, rx: mpsc::Receiver<String>) {
        self.answer_rxs.insert(run_id, rx);
    }

    /// Submit a root task for execution by a worker.
    pub async fn submit_root(
        &mut self,
        run_id: String,
        spec: TaskSpec,
    ) -> Result<(), sea_orm::DbErr> {
        self.register_root(run_id.clone(), 0);

        let assignment = TaskAssignment {
            task_id: run_id.clone(),
            parent_task_id: None,
            run_id,
            spec,
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        };

        self.transport
            .assign(assignment)
            .await
            .map_err(|e| sea_orm::DbErr::Custom(e.to_string()))
    }

    /// Register a root task that is already running externally.
    ///
    /// Use this when the pipeline was started outside the coordinator (e.g.,
    /// via `PipelineBuilder::start()`) and its events/outcomes are being
    /// forwarded to the coordinator's transport by a virtual worker.
    /// Unlike [`Coordinator::submit_root`], this does NOT publish an assignment.
    ///
    /// `next_seq` should be 0 for fresh runs or `max_existing_seq + 1` for
    /// cold-resumed runs to avoid event seq conflicts.
    pub fn register_root(&mut self, run_id: String, next_seq: i64) {
        let task_id = run_id.clone();
        self.tasks.insert(
            task_id,
            TaskNode {
                run_id,
                parent_task_id: None,
                status: TaskStatus::Running,
                suspend_data: None,
                next_seq,
                suspended_at: None,
                original_spec: None,
                // Root tasks are never loop iterations.
                loop_iteration: None,
            },
        );
    }

    /// Process pending resumes from crash recovery. Call this after `from_db`
    /// to resume parents that were waiting on children that completed before
    /// the crash. One the caller marked [`PendingResume::already_assigned`] is
    /// recorded as running and not assigned again.
    pub async fn process_pending_resumes(&mut self, resumes: Vec<PendingResume>) {
        for resume in resumes {
            if resume.already_assigned {
                self.resume_already_assigned(&resume.parent_task_id);
                continue;
            }
            tracing::info!(
                target: "coordinator",
                parent_id = %resume.parent_task_id,
                answer_len = resume.answer.len(),
                "resuming parent from crash recovery"
            );
            // Crash-recovery resume: replay the persisted child answer with the
            // fan-out's real outcome (`child_status`), as the live path would.
            self.resume_parent(&resume.parent_task_id, resume.answer, resume.child_status)
                .await;
        }
    }
}

// ── Loop helper enum ────────────────────────────────────────────────────────

pub(super) enum LoopAction {
    WorkerEvent {
        task_id: String,
        event_type: String,
        payload: serde_json::Value,
    },
    WorkerOutcome {
        task_id: String,
        outcome: TaskOutcome,
    },
    HumanAnswer {
        task_id: String,
        answer: String,
    },
    /// A worker handed a task back unrun (`WorkerMessage::Defer`).
    ///
    /// On the durable transport this never reaches the coordinator — the
    /// send side turns it into the queue's delayed-visibility write. It is
    /// modelled here because in-memory transports pass every message through,
    /// and mapping it onto an existing action would make a task that did not
    /// run look like one that did.
    TaskDeferred {
        task_id: String,
        delay_secs: u64,
        reason: String,
    },
    TransportClosed,
    /// A suspend timeout expired — loop back to check_suspend_timeouts.
    SuspendTimeout,
}

impl LoopAction {
    /// What the loop does with a message from the transport; `None` is the
    /// transport closing.
    pub(super) fn from_message(msg: Option<WorkerMessage>) -> Self {
        match msg {
            Some(WorkerMessage::Event {
                task_id,
                event_type,
                payload,
            }) => LoopAction::WorkerEvent {
                task_id,
                event_type,
                payload,
            },
            Some(WorkerMessage::Outcome {
                task_id, outcome, ..
            }) => LoopAction::WorkerOutcome { task_id, outcome },
            Some(WorkerMessage::Defer {
                task_id,
                delay_secs,
                reason,
                ..
            }) => LoopAction::TaskDeferred {
                task_id,
                delay_secs,
                reason,
            },
            None => LoopAction::TransportClosed,
        }
    }
}

// The stored `source_type` strings and the spec-to-source-type mapping are
// `agentic-core`'s since domain AC0a, beside the `TaskSpec` they read, so the
// orchestrator spells no variant. Re-exported here (T0 vocabulary); callers
// outside this crate name them at `agentic_core::task_kind`.
pub use agentic_core::task_kind::{
    AIRWAY_SOURCE_TYPE, COMPILE_GIT_SOURCE_TYPE, COMPILE_SOURCE_TYPE,
};

/// Derive the `source_type` for a child run from its `TaskSpec`
/// ([`TaskSpec::source_type`]).
///
/// Crate-visible so the worker can stamp `spec_kind` on lifecycle events
/// (`worker_task_claimed`, `task_failed`) without re-implementing the
/// mapping.
pub(crate) fn source_type_for_spec(spec: &TaskSpec) -> String {
    spec.source_type()
}

#[cfg(test)]
#[path = "source_type_tests.rs"]
mod source_type_tests;
