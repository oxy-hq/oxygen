//! `AnalyticsRuns` over `PipelineBuilder`, the queued-run functions, the
//! headless runs and the analytics run-record facades.

use std::sync::Arc;

use agentic_analytics::AnalyticsEvent;
use agentic_core::airconductor::ExecutingTask;
use agentic_core::events::Event;
use agentic_runtime::drivers::{
    AnalyticsRunRecord, AnalyticsRuns, DriveArgs, EventRow, HeadlessMode, HeadlessRequest,
    InsertRun, RecordedRuntime, ResumeAnalytics, StartAnalytics, StartedRun, ThreadHistoryTurn,
};
use agentic_runtime::errors::{HeadlessError, PipelineError, PipelineStartError};
use agentic_runtime::queued_run::heartbeat::Beating;
use agentic_runtime::queued_run::memory_merge::{MemoryMergeRequest, MergeOutcome};
use agentic_runtime::queued_run::{ChatStart, ExecutionStamp, QueueChatError, QueuedAnalyticsRun};
use agentic_runtime::react::MergeReport;
use agentic_runtime::retry::RetryError;
use agentic_runtime::usage::LlmUsageReport;
use async_trait::async_trait;
use futures::future::BoxFuture;
use sea_orm::DbErr;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{PipelineDeps, PipelineDrivers};
use crate::platform::{PlatformContext, Requester, workspace_of};
use crate::{PipelineBuilder, StartedPipeline, queued_run};

/// The builder a [`StartAnalytics`] describes: each field, its setter.
fn builder_for(start: StartAnalytics) -> PipelineBuilder {
    let StartAnalytics {
        platform,
        agent_id,
        question,
        workspace_id,
        thread_id,
        thinking_mode,
        run_metadata,
        human_input,
        existing_run,
        recorded_runtime,
        analytics_sql_mode,
    } = start;
    let mut builder = PipelineBuilder::new(platform)
        .workspace_id(workspace_id)
        .question(&question)
        .thinking_mode(thinking_mode);
    if let Some(thread_id) = thread_id {
        builder = builder.thread(thread_id);
    }
    for (key, value) in run_metadata {
        builder = builder.run_metadata(&key, value);
    }
    if let Some(provider) = human_input {
        builder = builder.human_input(provider);
    }
    if let Some(run_id) = existing_run {
        builder = builder.existing_run(run_id);
    }
    if let RecordedRuntime::Read(runtime) = recorded_runtime {
        builder = builder.recorded_runtime(runtime);
    }
    if analytics_sql_mode {
        builder = builder.analytics_sql_mode();
    }
    builder.analytics(&agent_id)
}

/// A [`StartedPipeline`] behind the port, with the deps its drive runs on.
struct PipelineStartedRun {
    started: StartedPipeline,
    deps: PipelineDeps,
}

impl StartedRun for PipelineStartedRun {
    fn run_id(&self) -> &str {
        &self.started.run_id
    }

    fn source_type(&self) -> &str {
        &self.started.source_type
    }

    fn drive(self: Box<Self>, args: DriveArgs) -> BoxFuture<'static, ()> {
        let Self { started, deps } = *self;
        Box::pin(crate::drive_with_coordinator(
            started,
            deps.db,
            deps.runtime,
            args.answer_rx,
            args.cancel_rx,
            args.platform,
            deps.router,
        ))
    }

    fn beside_the_pipeline(self: Box<Self>, beating: Beating) -> ExecutingTask {
        queued_run::beside_the_pipeline(self.started, beating)
    }
}

impl PipelineDrivers {
    fn started(&self, started: StartedPipeline) -> Box<dyn StartedRun> {
        Box::new(PipelineStartedRun {
            started,
            deps: self.deps.clone(),
        })
    }
}

/// Forward typed events to `rows` as `(event_type, payload)` until the run
/// drops its sender. Awaited beside the run, never spawned, so every row is
/// delivered before the answer is returned.
async fn forward_rows(
    mut events: mpsc::Receiver<Event<AnalyticsEvent>>,
    rows: mpsc::Sender<EventRow>,
) {
    while let Some(event) = events.recv().await {
        if rows.send(event.serialize()).await.is_err() {
            break;
        }
    }
}

fn meta_record(meta: agentic_analytics::AnalyticsRunMeta) -> AnalyticsRunRecord {
    AnalyticsRunRecord {
        run_id: meta.run_id,
        agent_id: meta.agent_id,
        spec_hint: meta.spec_hint,
        thinking_mode: meta.thinking_mode,
    }
}

#[async_trait]
impl AnalyticsRuns for PipelineDrivers {
    async fn start(
        &self,
        start: StartAnalytics,
    ) -> Result<Box<dyn StartedRun>, PipelineStartError> {
        // Awaited here, in the caller's future: a dropped caller drops the
        // start and its guard (`start_guard`). Boxed, as its callers box it:
        // the start's future is a large one.
        let started = Box::pin(builder_for(start).start(self.db())).await?;
        Ok(self.started(started))
    }

    async fn resume(&self, resume: ResumeAnalytics) -> Result<Box<dyn StartedRun>, PipelineError> {
        let ResumeAnalytics {
            platform,
            workspace_id,
            question,
            thread_id,
            run_id,
            source_type,
            agent_id,
            resume_data,
            answer,
        } = resume;
        let mut builder = PipelineBuilder::new(platform)
            .workspace_id(workspace_id)
            .question(&question);
        if let Some(thread_id) = thread_id {
            builder = builder.thread(thread_id);
        }
        let started = Box::pin(builder.resume(
            self.db(),
            &run_id,
            &source_type,
            &agent_id,
            resume_data,
            answer,
        ))
        .await?;
        Ok(self.started(started))
    }

    async fn retry(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        run_id: &str,
    ) -> Result<String, RetryError> {
        let workspace = workspace_of(&platform);
        crate::retry::retry_run(self.db(), workspace_id, workspace.as_ref(), run_id).await
    }

    async fn queue_chat(
        &self,
        platform: &Arc<dyn PlatformContext>,
        chat: ChatStart,
        requester: Requester,
    ) -> Result<String, QueueChatError> {
        queued_run::queue_chat(self.db(), platform, chat, requester).await
    }

    async fn check_agent(
        &self,
        platform: &Arc<dyn PlatformContext>,
        agent_id: &str,
    ) -> Result<(), PipelineError> {
        queued_run::check_analytics_agent(platform, agent_id).await
    }

    async fn seed_queued(&self, run: &QueuedAnalyticsRun) -> Result<(), DbErr> {
        queued_run::seed_queued_analytics_run(self.db(), run).await
    }

    async fn memory_merge(
        &self,
        platform: &dyn PlatformContext,
        request: &MemoryMergeRequest,
    ) -> Result<MergeOutcome, String> {
        queued_run::memory_merge::run_memory_merge(platform, self.db(), request).await
    }

    async fn merge_eval_notes(
        &self,
        platform: Arc<dyn PlatformContext>,
        agent_ref: &str,
        notes: &std::path::Path,
    ) -> Result<Option<MergeReport>, String> {
        crate::merge_eval_notes(platform, agent_ref, notes).await
    }

    fn execution_stamp(&self) -> Arc<dyn ExecutionStamp> {
        Arc::new(queued_run::AnalyticsExecutionStamp)
    }

    async fn headless(&self, request: HeadlessRequest) -> Result<String, HeadlessError> {
        let HeadlessRequest {
            platform,
            agent_ref,
            prompt,
            mode,
        } = request;
        match mode {
            HeadlessMode::Answer => crate::run_agentic_answer(platform, &agent_ref, prompt)
                .await
                .map_err(HeadlessError::Run),
            HeadlessMode::Eval => crate::run_agentic_eval(platform, &agent_ref, prompt).await,
            HeadlessMode::Stream(rows) => {
                let (events, typed) = mpsc::channel(256);
                let run = crate::run_agentic_streaming(platform, &agent_ref, prompt, events);
                let (answer, ()) = tokio::join!(run, forward_rows(typed, rows));
                answer.map_err(HeadlessError::Run)
            }
            HeadlessMode::StreamWithStates(rows, memory) => {
                let (events, typed) = mpsc::channel(256);
                let run = crate::run_agentic_streaming_with_states(
                    platform, &agent_ref, prompt, events, &memory,
                );
                let (answer, ()) = tokio::join!(run, forward_rows(typed, rows));
                answer.map_err(HeadlessError::Run)
            }
        }
    }

    async fn insert_run(&self, run: InsertRun) -> Result<(), DbErr> {
        crate::insert_run(
            self.db(),
            &run.run_id,
            &run.agent_id,
            &run.question,
            run.thread_id,
            run.thinking_mode,
            run.workspace_id,
        )
        .await
    }

    async fn update_run_done(
        &self,
        run_id: &str,
        answer: &str,
        spec_hint: Option<serde_json::Value>,
    ) -> Result<(), DbErr> {
        crate::update_run_done(self.db(), run_id, answer, spec_hint).await
    }

    async fn update_run_thinking_mode(
        &self,
        run_id: &str,
        thinking_mode: Option<String>,
    ) -> Result<(), DbErr> {
        crate::update_run_thinking_mode(self.db(), run_id, thinking_mode).await
    }

    async fn get_analytics_extension(
        &self,
        run_id: &str,
    ) -> Result<Option<AnalyticsRunRecord>, DbErr> {
        Ok(crate::get_analytics_extension(self.db(), run_id)
            .await?
            .map(meta_record))
    }

    async fn get_analytics_extensions(
        &self,
        run_ids: &[String],
    ) -> Result<Vec<AnalyticsRunRecord>, DbErr> {
        Ok(crate::get_analytics_extensions(self.db(), run_ids)
            .await?
            .into_iter()
            .map(meta_record)
            .collect())
    }

    async fn get_thread_history(
        &self,
        thread_id: Uuid,
        limit: u64,
    ) -> Result<Vec<ThreadHistoryTurn>, DbErr> {
        crate::get_thread_history(self.db(), thread_id, limit).await
    }

    async fn usage_report(&self, run_id: &str) -> Result<Option<LlmUsageReport>, DbErr> {
        crate::usage::usage_report_for_run(self.db(), run_id).await
    }

    async fn usage_reports(
        &self,
        run_ids: &[String],
    ) -> Result<std::collections::HashMap<String, LlmUsageReport>, DbErr> {
        crate::usage::usage_reports_for_runs(self.db(), run_ids).await
    }
}
