//! `AgentAskExecutor`: drives a queued custom-app ask
//! (`TaskSpec::Custom { kind: "custom_app_agent_ask" }`) on whichever process
//! claimed it. Registered on every driver's `CustomTaskRegistry` by
//! `oxy-server`'s `drivers::driver_tasks`, unconditionally, with the analytics
//! driver port it starts the ask on (depth agentic-4 B3; a `SurfaceSeams::tasks`
//! seam before, which cannot carry the port); `PipelineTaskExecutor` delegates
//! the kind here.
//!
//! Every live ask reaches it: the start queues the kind (`super::start`). See
//! [`super::task`].
//!
//! The pipeline is the handler's own — [`super::pipeline::ask_pipeline`] is
//! the one definition both build from, so a queued ask carries its thread and
//! can stop to ask its user a question exactly as a handler-driven one does.
//! (`TaskSpec::Agent`, what the scheduler seeds, does neither: it never sets
//! the thread and it installs `NoClarificationProvider`.) What differs is who
//! runs it and what they know:
//!
//! * **Identity is rebuilt, not inherited.** An executor is handed an
//!   assignment and nothing else — never the platform context the driver loop
//!   built for the workspace, which carries no subject. [`prepare`] reads the
//!   caller off the run row and builds the context through
//!   `custom_apps_gates::build_caller_context`, the function the handler's own
//!   context goes through. A run with no caller record is failed, not driven.
//! * **An ask's pipeline starts at most once.** An analytics run keeps no
//!   checkpoint until it suspends, so a second attempt would start it again
//!   from the top: a second copy of every `text_delta` on a stream the client
//!   is reading, a second LLM bill, and every automation the agent delegates
//!   to run twice. An attempt therefore takes the run before it starts
//!   anything — one atomic stamp of `execution_started_at` — and an attempt
//!   that finds the stamp there never starts it ([`admission`]).
//! * **An attempt that does not start the pipeline reports through the same
//!   channels one that does would.** The coordinator owns the run's row and
//!   its event log, so a refusal is an event and an outcome ([`Settled`]),
//!   never a write of this executor's own.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::TaskAssignment;
use agentic_core::task_executor::TaskExecutor;
use agentic_runtime::entity::run;
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use sentry::SentryFutureExt;
use tracing::Instrument;

use super::caller::CallerContextError;
use super::pipeline::ask_pipeline;
use super::task::{self, QueuedAsk};
use crate::ports::{AgentContext, AgentWorkspaces};
use agentic_runtime::drivers::{AnalyticsRuns, RecordedRuntime};
use agentic_runtime::queued_run::{self as queued_analytics, Settled, admission, heartbeat};

pub use agentic_runtime::queued_run::INTERRUPTED_MESSAGE;

pub struct AgentAskExecutor {
    pub db: DatabaseConnection,
    /// The port the caller's context is built through (domain S3-7 CA-d3;
    /// the runtime host before, depth E3).
    pub workspaces: Arc<dyn AgentWorkspaces>,
    /// The analytics driver port the ask is started on, and whose execution
    /// stamp the attempt takes the run with (depth agentic-4, B3).
    pub analytics: Arc<dyn AnalyticsRuns>,
}

#[async_trait]
impl TaskExecutor for AgentAskExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        task::accept(&assignment.spec)?;
        let span = tracing::info_span!("custom_app_agent_ask.job", run_id = %assignment.run_id);
        // A driver has no request hub. The ask carries a bundle's prompt and
        // the warehouse errors answering it, and the pipeline's own tasks
        // inherit the hub that is current when they are spawned — so the
        // custom-app tag has to be in place before the pipeline starts
        // (`middlewares::sentry_surface`).
        let hub = oxy_telemetry::sentry_filter::custom_app_hub();
        Ok(self
            .claim(&assignment.run_id)
            .instrument(span)
            .bind_hub(hub)
            .await)
    }
}

impl AgentAskExecutor {
    /// One claimed attempt, start to report: the pipeline's own task when this
    /// attempt is the one that starts it, a settled one otherwise.
    async fn claim(&self, run_id: &str) -> ExecutingTask {
        queued_analytics::attempt(
            &self.db,
            self.analytics.execution_stamp(),
            run_id,
            |run| async move {
                prepare(&self.db, &run, &*self.workspaces)
                    .await
                    .map_err(|e| unprepared(run_id, e))
            },
            |prepared, beating| self.start(prepared, beating),
        )
        .await
    }

    /// Start the pipeline of a begun ask. Its heartbeat beats beside it until
    /// the pipeline stops — at a terminal outcome or at a suspension.
    async fn start(&self, prepared: PreparedAsk, beating: heartbeat::Beating) -> ExecutingTask {
        let PreparedAsk { ask, context } = prepared;
        let mut start = ask_pipeline(
            context.platform(),
            ask.workspace_id,
            &ask.question,
            ask.thread_id,
            &ask.agent_id,
        );
        start.existing_run = Some(ask.run_id.clone());
        start.recorded_runtime = RecordedRuntime::Read(ask.recorded_runtime.clone());
        // Awaited here, in this attempt's future: the port spawns nothing
        // before it returns. Boxed: the start's future is a large one, and
        // this runs on a driver task's stack beside the claim loop's.
        match Box::pin(self.analytics.start(start)).await {
            Ok(started) => started.beside_the_pipeline(beating),
            Err(e) => {
                beating.stop().await;
                tracing::warn!(run_id = %ask.run_id, error = %e, "agent ask: pipeline start failed");
                Settled::failed(e.to_string()).into_task()
            }
        }
    }
}

/// Everything an ask needs once its identity has been re-established.
pub struct PreparedAsk {
    pub ask: QueuedAsk,
    /// Built for the caller: their id as subject, no role, at their pin.
    pub context: Box<dyn AgentContext>,
}

/// Why a claimed ask could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    /// The run row does not describe an ask anyone may drive: it names no
    /// agent, or records no caller (or one that does not read back).
    #[error("{0}")]
    NotAnAsk(String),
    /// The caller's context could not be built.
    #[error(transparent)]
    Context(#[from] CallerContextError),
}

impl PrepareError {
    /// Might the same attempt succeed a minute from now?
    ///
    /// Yes for a failed read of the workspace row, and for a context that
    /// answers `503` — the builder's "not compiled yet, retry". Nothing has
    /// started at this point, so trying again costs nothing but the wait.
    ///
    /// No for everything else, including a `500` from the context builder: it
    /// cannot tell a blip from a workspace whose config will never load, and
    /// retrying the second would leave the bundle's stream open for a day
    /// where an `error` now lets its user ask again. That is also what the
    /// same failure does to a staging (handler-driven) ask.
    fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Context(CallerContextError::Lookup(_))
                | Self::Context(CallerContextError::Build(503))
        )
    }
}

/// Rebuild, on the driver, what the handler had in hand when it started the
/// ask. The workspace row is re-read rather than carried: it is what names the
/// working copy and the promoted revision *now*, on *this* node.
pub async fn prepare(
    db: &DatabaseConnection,
    run: &run::Model,
    workspaces: &dyn AgentWorkspaces,
) -> Result<PreparedAsk, PrepareError> {
    let ask = QueuedAsk::from_run(run).map_err(PrepareError::NotAnAsk)?;
    let context = ask.caller.context(db, ask.workspace_id, workspaces).await?;
    Ok(PreparedAsk { ask, context })
}

/// The report of an attempt whose ask could not be prepared. The run is not
/// begun yet, so a failure that may pass is handed back to be tried again;
/// one that will not is the end of the ask.
fn unprepared(run_id: &str, e: PrepareError) -> Settled {
    if e.is_transient() {
        admission::step_aside(run_id, format!("the ask could not be prepared yet: {e}"))
    } else {
        Settled::failed(e.to_string())
    }
}

#[cfg(test)]
mod tests;
