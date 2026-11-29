//! The host port that runs a `TaskSpec::Compile`, beside the [`ExecutingTask`]
//! it hands back (depth E3, the first E6-aligned split: a pipeline port moved
//! to the crate that owns its types). `agentic-pipeline` re-exports
//! [`CompileDispatcher`] at `platform::CompileDispatcher`.
//!
//! The compile worker touches the compile boundary's schema, which no agentic
//! crate depends on, so the host implements both traits and the composition
//! root wires the factory into every context that drives compile tasks.

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::DatabaseConnection;

use crate::worker::ExecutingTask;

/// Dispatch a compile task: the in-flight [`ExecutingTask`] the runtime worker
/// drives to completion.
#[async_trait]
pub trait CompileDispatcher: Send + Sync {
    /// `from_git` is `TaskSpec::Compile::from_git`: fetch the commit `git_sha`
    /// names rather than read a working copy.
    ///
    /// `task_id` is the queue row being executed. It is how the host learns when
    /// the compile was asked for, which a delayed (retried) one needs in order
    /// not to promote over a compile that started after it was asked.
    #[allow(clippy::too_many_arguments)]
    async fn dispatch(
        &self,
        workspace_id: uuid::Uuid,
        git_sha: Option<String>,
        branch: Option<String>,
        promote: bool,
        kind: Option<String>,
        owner_user_id: Option<uuid::Uuid>,
        from_git: bool,
        task_id: &str,
    ) -> Result<ExecutingTask, String>;
}

/// Build a [`CompileDispatcher`] over a context's database handle. A context
/// holds the factory, not a dispatcher, so the gates that decide whether it
/// may compile at all (a database handle, no held writes) stay the context's.
pub trait CompileDispatcherFactory: Send + Sync {
    fn for_db(&self, db: Arc<DatabaseConnection>) -> Arc<dyn CompileDispatcher>;
}
