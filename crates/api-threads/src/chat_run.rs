//! `ChatRunExecutor`: drives a queued chat run
//! (`TaskSpec::Custom { kind: "analytics_chat_run" }`) on whichever process
//! claimed it. Registered into the `CustomTaskRegistry` by `oxy-server`'s
//! `drivers::driver_tasks`; `PipelineTaskExecutor` delegates the kind here.
//!
//! Since depth agentic-4 (B3) it starts the chat through the analytics driver
//! port (`agentic_runtime::drivers::AnalyticsRuns`), a required field, instead
//! of `agentic-pipeline`: the claim-safe sequence is
//! `agentic_runtime::queued_run::attempt` on the port's execution stamp, the
//! start is awaited in this attempt's future, and a started run is handed to
//! the worker by `StartedRun::beside_the_pipeline`.
//!
//! Up from `oxy-workspace-runtime`'s `queued_analytics::chat` in depth E6
//! (4/5): it composes that crate's requester context with a pipeline start,
//! as the custom-app ask's executor does in `oxy-api-custom-apps`.
//!
//! Every plain chat reaches it: `agentic-http`'s `create_run` queues the kind
//! (`queue_chat`). It was registered a release ahead of that start, so no
//! driver is left that fails the kind as unknown — the order the custom-app
//! ask took (`internal-docs/worker-fleet.md` § "Chat runs").
//!
//! It is the handler's drive by construction where it can be, and says where
//! it cannot:
//!
//! * **The pipeline is the handler's.** `agentic_runtime::queued_run::ChatStart`
//!   is the one description both build from ([`chat_start`]): the thread travels, the thinking
//!   mode travels, and no human-input provider is installed over the default,
//!   so the agent can still stop to ask its user a question. (`TaskSpec::Agent`,
//!   what the scheduler seeds, does neither.) Only a plain chat is queued:
//!   onboarding and the Builder domain edit the working copy and stay with the
//!   request that starts them.
//! * **The identity is the request's.** The run records its requester
//!   (`oxy_workspace_runtime::queued_analytics::requester`); the context is built for that user at that role.
//!   A run with no record is failed, never driven as the driver.
//! * **No Builder bridges of its own.** The run's pipeline is built without
//!   them, as an ask's is. Nothing in an analytics run reaches for them: its
//!   delegation to the Builder was removed with the IDE.
//! * **Its pipeline starts at most once**, through [`attempt`]: a
//!   re-claimed run resumes from its suspension (recovery's), closes as
//!   interrupted, or steps aside for the attempt still beating.

use std::sync::Arc;

use agentic_core::delegation::{TaskAssignment, TaskSpec};
use agentic_runtime::drivers::{AnalyticsRuns, RecordedRuntime, StartAnalytics};
use agentic_runtime::entity::run;
use agentic_runtime::platform::PlatformContext;
use agentic_runtime::queued_run::{
    CHAT_RUN_KIND, ChatStart, Settled, admission, attempt, heartbeat,
};
use agentic_runtime::requester::Requester;
use agentic_runtime::worker::{ExecutingTask, TaskExecutor};
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use tracing::Instrument;

use oxy_workspace_runtime::project_ctx::OxyProjectContext;
use oxy_workspace_runtime::queued_analytics::requester::{
    RequesterContextError, requester_context,
};
use oxy_workspace_runtime::runtime_host::RuntimeHost;

pub struct ChatRunExecutor {
    pub db: DatabaseConnection,
    /// The host ports the requester's context is built with (depth E3).
    pub host: RuntimeHost,
    /// The analytics driver port the chat is started on, and whose execution
    /// stamp the attempt takes the run with (depth agentic-4, B3).
    pub analytics: Arc<dyn AnalyticsRuns>,
}

/// Refuse any spec that is not a queued chat, rather than guess at it.
pub fn accept(spec: &TaskSpec) -> Result<(), String> {
    match spec {
        TaskSpec::Custom { kind, .. } if kind == CHAT_RUN_KIND => Ok(()),
        TaskSpec::Custom { kind, .. } => Err(format!("unknown chat-run kind: {kind}")),
        other => Err(format!("unexpected spec for a chat run: {other:?}")),
    }
}

#[async_trait]
impl TaskExecutor for ChatRunExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        accept(&assignment.spec)?;
        let span = tracing::info_span!("analytics_chat_run.job", run_id = %assignment.run_id);
        let run_id = assignment.run_id.as_str();
        Ok(attempt(
            &self.db,
            self.analytics.execution_stamp(),
            run_id,
            |run| async move {
                prepare(&self.db, &run, &self.host)
                    .await
                    .map_err(|e| unprepared(run_id, e))
            },
            |prepared, beating| self.start(prepared, beating),
        )
        .instrument(span)
        .await)
    }
}

impl ChatRunExecutor {
    async fn start(&self, prepared: PreparedChat, beating: heartbeat::Beating) -> ExecutingTask {
        let PreparedChat {
            run_id,
            chat,
            context,
        } = prepared;
        let start = chat_start(&chat, Arc::new(context), run_id.clone());
        // Awaited here, in this attempt's future: the port spawns nothing
        // before it returns. Boxed: the start's future is a large one, and
        // this runs on a driver task's stack beside the claim loop's.
        match Box::pin(self.analytics.start(start)).await {
            Ok(started) => started.beside_the_pipeline(beating),
            Err(e) => {
                beating.stop().await;
                tracing::warn!(%run_id, error = %e, "chat run: pipeline start failed");
                Settled::failed(e.to_string()).into_task()
            }
        }
    }
}

/// The start a claimed chat is driven with: what
/// `agentic_pipeline::queued_run::chat_builder` builds, on the run that
/// already exists. Every field the builder sets is set here, the recorded
/// runtime included (read off the row, so `Read` even when it is absent), and
/// nothing else: no human-input provider over the default, no run metadata
/// (the row is the run).
pub fn chat_start(
    chat: &ChatStart,
    platform: Arc<dyn PlatformContext>,
    run_id: String,
) -> StartAnalytics {
    let mut start = StartAnalytics::new(platform, &chat.agent_id, &chat.question);
    start.workspace_id = chat.workspace_id;
    start.thread_id = chat.thread_id;
    start.thinking_mode = chat.thinking_mode;
    start.recorded_runtime = RecordedRuntime::Read(chat.recorded_runtime.clone());
    start.existing_run = Some(run_id);
    start
}

/// Everything a chat run needs once its identity has been re-established.
pub struct PreparedChat {
    pub run_id: String,
    pub chat: ChatStart,
    /// Built for the requester: their id as subject, at their recorded role.
    pub context: OxyProjectContext,
}

/// Why a claimed chat run could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum PrepareError {
    /// The row does not describe a chat anyone may drive: it names no agent,
    /// or records no requester (or one that does not read back).
    #[error("{0}")]
    NotAChat(String),
    #[error(transparent)]
    Context(#[from] RequesterContextError),
}

/// Rebuild, on the driver, what the handler had when it started the chat.
pub async fn prepare(
    db: &DatabaseConnection,
    run: &run::Model,
    host: &RuntimeHost,
) -> Result<PreparedChat, PrepareError> {
    let chat = ChatStart::from_run(run).map_err(PrepareError::NotAChat)?;
    let requester = Requester::recorded(run.metadata.as_ref())
        .map_err(PrepareError::NotAChat)?
        .ok_or_else(|| {
            PrepareError::NotAChat(
                "the run records no requester, so there is nobody to run it as".to_string(),
            )
        })?;
    let context = requester_context(db, run.workspace_id, &requester, host).await?;
    Ok(PreparedChat {
        run_id: run.id.clone(),
        chat,
        context,
    })
}

/// The report of an attempt whose chat could not be prepared. Nothing has
/// begun, so a failure that may pass is handed back to be tried again; one
/// that will not ends the run, on its log.
fn unprepared(run_id: &str, e: PrepareError) -> Settled {
    match &e {
        PrepareError::Context(ctx) if ctx.is_transient() => admission::step_aside(
            run_id,
            format!("the chat run could not be prepared yet: {e}"),
        ),
        _ => Settled::failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use agentic_core::delegation::TaskOutcome;

    use super::*;

    #[test]
    fn only_a_queued_chat_is_accepted() {
        assert!(accept(&agentic_runtime::queued_run::chat_run_spec()).is_ok());
        let ask = TaskSpec::Custom {
            kind: "custom_app_agent_ask".into(),
            payload: serde_json::json!({}),
        };
        assert!(accept(&ask).unwrap_err().contains("unknown chat-run kind"));
        let agent = TaskSpec::Agent {
            agent_id: "sales".into(),
            question: "q".into(),
            extra: None,
        };
        assert!(accept(&agent).unwrap_err().contains("unexpected spec"));
    }

    /// Nothing has begun, so a context that may build a minute later is tried
    /// again; everything else ends the run on its log.
    #[test]
    fn only_a_failure_that_may_pass_is_retried() {
        for transient in [
            RequesterContextError::Lookup("connection reset".into()),
            RequesterContextError::NotCompiled,
        ] {
            let settled = unprepared("run-1", PrepareError::Context(transient));
            assert!(settled.event.is_none());
            assert!(matches!(settled.outcome, TaskOutcome::Deferred { .. }));
        }
        for permanent in [
            PrepareError::NotAChat("the run records no requester".into()),
            PrepareError::Context(RequesterContextError::WorkspaceGone),
            PrepareError::Context(RequesterContextError::NoPath),
            PrepareError::Context(RequesterContextError::Build),
            PrepareError::Context(RequesterContextError::Role("root".into())),
        ] {
            let reason = permanent.to_string();
            let settled = unprepared("run-1", permanent);
            let (event_type, _) = settled.event.expect("on the log");
            assert_eq!(event_type, "error", "{reason}");
            assert!(matches!(&settled.outcome, TaskOutcome::Failed(m) if *m == reason));
        }
    }
}
