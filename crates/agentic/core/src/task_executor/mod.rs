//! [`TaskExecutor`], what the worker hands each claimed task to, and the two
//! registries that dispatch by kind: [`TaskRegistry`] (a task's
//! [`crate::task_kind::TaskKind`]) and [`CustomTaskRegistry`] (a `custom`
//! task's inner kind) (domain AC1a). [`until_cancelled`] is how a one-shot
//! executor's work observes the token it hands back.
//!
//! Moved here from `agentic_runtime::orchestrator::worker`, which re-exports
//! each item at its old path. Every surface that runs a kind implements the
//! executor, and when the orchestrator splits into its queue and worker crates
//! (AC1) neither those surfaces' domains nor agentic-runtime may name the
//! worker crate, so the contract is kernel vocabulary. A resume reads the run
//! as the run ledger hands it ([`crate::run_ledger::LedgerRun`]), not as a
//! database row.

use async_trait::async_trait;

use crate::airconductor::ExecutingTask;
use crate::delegation::TaskAssignment;
use crate::execution_limit::ExecutionLimit;
use crate::human_input::SuspendedRunData;
use crate::run_ledger::LedgerRun;

mod cancel;
mod custom;
mod kinds;

pub use cancel::until_cancelled;
pub use custom::{CustomTaskRegistry, no_custom_executor};
pub use kinds::{DuplicateTaskKind, TaskRegistry, unregistered_kind};

/// Knows how to start pipelines and automations.
///
/// Implemented by the pipeline layer (`agentic-pipeline`), which has access to
/// all domain crates. The runtime only sees this trait.
#[async_trait]
pub trait TaskExecutor: Send + Sync + 'static {
    /// Start executing a task assignment, returning a handle to the running task.
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String>;

    /// Resume a task from saved state after a server restart.
    ///
    /// Called by the recovery pipeline for tasks that were running or
    /// suspended when the server crashed. The default implementation
    /// returns an error — implementors that support restart-resume
    /// should override this.
    async fn resume_from_state(
        &self,
        _run: &LedgerRun,
        _suspend_data: Option<SuspendedRunData>,
    ) -> Result<ExecutingTask, String> {
        Err("resume_from_state not supported".to_string())
    }

    /// How long one attempt of `assignment` may run, or `None` for no limit.
    ///
    /// The worker asks at the claim and enforces the answer
    /// ([`crate::execution_limit`]). The default is no limit, which is what a
    /// bare executor always had; the pipeline's executor answers from its
    /// registry's table, so every task a host's worker claims has one.
    fn execution_limit(&self, _assignment: &TaskAssignment) -> Option<ExecutionLimit> {
        None
    }
}
