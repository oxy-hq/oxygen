//! The host port that runs a compile task, beside the [`ExecutingTask`]
//! it hands back (depth E3, the first E6-aligned split: a pipeline port moved
//! to the crate that owns its types). `agentic-pipeline` re-exports
//! [`CompileDispatcher`] at `platform::CompileDispatcher`.
//!
//! The compile worker touches the compile boundary's schema, which no agentic
//! crate depends on, so the host implements both traits and the composition
//! root wires the factory into every context that drives compile tasks.
//!
//! The port hands over the whole [`TaskAssignment`], not its fields (domain
//! AC0a part 2): the compile kind's payload is `oxy-compile-runtime`'s
//! `task::CompileTask`, and the host decodes it there, so nothing on the
//! agentic side names a compile's fields.

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::DatabaseConnection;

use agentic_core::airconductor::ExecutingTask;

/// Re-exported so an implementation names the task it is handed through this
/// crate, as the test harness below `agentic-core` does.
pub use agentic_core::delegation::TaskAssignment;

/// Dispatch a compile task: the in-flight [`ExecutingTask`] the runtime worker
/// drives to completion.
#[async_trait]
pub trait CompileDispatcher: Send + Sync {
    /// Run the `compile` task `assignment` carries.
    ///
    /// The implementation decodes the payload from `assignment.spec` and fails
    /// the task (`Err`) when it is not a compile's, never guessing a default.
    /// `assignment.task_id` is the queue row being executed: how the host
    /// learns when the compile was asked for, which a delayed (retried) one
    /// needs in order not to promote over a compile that started after it was
    /// asked.
    async fn dispatch(&self, assignment: &TaskAssignment) -> Result<ExecutingTask, String>;
}

/// Build a [`CompileDispatcher`] over a context's database handle. A context
/// holds the factory, not a dispatcher, so the gates that decide whether it
/// may compile at all (a database handle, no held writes) stay the context's.
pub trait CompileDispatcherFactory: Send + Sync {
    fn for_db(&self, db: Arc<DatabaseConnection>) -> Arc<dyn CompileDispatcher>;
}
