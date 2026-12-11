//! [`AnalyticsRuns`]: the analytics driver port, and what it takes and returns.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::human_input::{HumanInputHandle, SuspendedRunData};
use async_trait::async_trait;
use futures::future::BoxFuture;
use sea_orm::DbErr;
use serde_json::{Map, Value};
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::errors::{HeadlessError, PipelineError, PipelineStartError};
use crate::eval_memory::EvalMemory;
use crate::platform::{PlatformContext, Requester};
use crate::queued_run::memory_merge::{MemoryMergeRequest, MergeOutcome};
use crate::queued_run::{
    ChatStart, ExecutionStamp, QueueChatError, QueuedAnalyticsRun, heartbeat::Beating,
};
use crate::retry::RetryError;
use crate::thinking_mode::ThinkingMode;
use crate::usage::LlmUsageReport;

/// What the existing run's row records as its `runtime`, for a start on a run
/// that already exists (`PipelineBuilder::recorded_runtime`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RecordedRuntime {
    /// Not read: a start that can ask a person reads it with one lookup.
    #[default]
    Unread,
    /// Read by the driver from the run row ([`crate::queued_run::recorded_runtime`]).
    Read(Option<String>),
}

/// An analytics start: every setter of `agentic_pipeline::PipelineBuilder`, as
/// fields. [`StartAnalytics::new`] gives the builder's defaults.
pub struct StartAnalytics {
    pub platform: Arc<dyn PlatformContext>,
    /// The agent to run (`PipelineBuilder::analytics`).
    pub agent_id: String,
    pub question: String,
    /// The workspace stamped on the run's row. Nil (the builder's default) is
    /// local single-workspace mode.
    pub workspace_id: Uuid,
    pub thread_id: Option<Uuid>,
    pub thinking_mode: ThinkingMode,
    /// Host keys merged into the run's `metadata` at insert. Ignored when
    /// [`Self::existing_run`] is set.
    pub run_metadata: Map<String, Value>,
    /// Overrides the default human-input provider.
    pub human_input: Option<HumanInputHandle>,
    /// Start on this run id and insert nothing: the row already exists.
    pub existing_run: Option<String>,
    pub recorded_runtime: RecordedRuntime,
    /// End the analytics FSM once SQL is produced.
    pub analytics_sql_mode: bool,
}

impl StartAnalytics {
    /// A start of `agent_id` on `question` with the builder's defaults.
    pub fn new(platform: Arc<dyn PlatformContext>, agent_id: &str, question: &str) -> Self {
        Self {
            platform,
            agent_id: agent_id.to_string(),
            question: question.to_string(),
            workspace_id: Uuid::nil(),
            thread_id: None,
            thinking_mode: ThinkingMode::Auto,
            run_metadata: Map::new(),
            human_input: None,
            existing_run: None,
            recorded_runtime: RecordedRuntime::Unread,
            analytics_sql_mode: false,
        }
    }
}

/// A resume of a suspended run with its user's answer
/// (`PipelineBuilder::resume`).
pub struct ResumeAnalytics {
    pub platform: Arc<dyn PlatformContext>,
    pub workspace_id: Uuid,
    pub question: String,
    pub thread_id: Option<Uuid>,
    pub run_id: String,
    /// Must be `analytics`; anything else is refused, as today.
    pub source_type: String,
    pub agent_id: String,
    pub resume_data: SuspendedRunData,
    pub answer: String,
}

/// What a request-driven drive needs from its caller: the run's answer and
/// cancel channels (registered in its `AgenticState`), and its platform. The
/// database, the runtime state and the task router are the drivers' own, the
/// ones `oxy-server` built `AgenticState` with, so a drive cannot be handed a
/// second `RuntimeState`.
pub struct DriveArgs {
    pub answer_rx: mpsc::Receiver<String>,
    pub cancel_rx: tokio::sync::watch::Receiver<bool>,
    pub platform: Arc<dyn PlatformContext>,
}

/// A started analytics run (`agentic_pipeline::StartedPipeline`), type-erased.
///
/// Exactly one of [`Self::drive`] or [`Self::beside_the_pipeline`] consumes it:
/// a request's run is driven by a coordinator the caller spawns, a queued run
/// is handed to the worker that claimed it.
pub trait StartedRun: Send {
    fn run_id(&self) -> &str;

    /// The run's `source_type` (`analytics`).
    fn source_type(&self) -> &str;

    /// `agentic_pipeline::drive_with_coordinator`, as a future the caller
    /// spawns, as it spawns that function today.
    fn drive(self: Box<Self>, args: DriveArgs) -> BoxFuture<'static, ()>;

    /// `agentic_pipeline::queued_run::beside_the_pipeline`: hand the run to
    /// the worker, and stop `beating` when the pipeline stops.
    fn beside_the_pipeline(self: Box<Self>, beating: Beating) -> ExecutingTask;
}

/// One serialized analytics event: `agentic_core::events::Event::serialize`'s
/// `(event_type, payload)`, the form the run-event log and SSE already use.
/// `Event::<agentic_analytics::AnalyticsEvent>::from_row` reads it back.
pub type EventRow = (String, Value);

/// Where a headless run's events go.
pub enum HeadlessMode {
    /// `run_agentic_answer`: one model call with the agent's instructions; no
    /// pipeline, no events.
    Answer,
    /// `run_agentic_eval`: the pipeline with events drained.
    Eval,
    /// `run_agentic_streaming`: every event, as a row.
    Stream(mpsc::Sender<EventRow>),
    /// `run_agentic_streaming_with_states`: every event including state
    /// transitions, as rows, with the eval harness's memory.
    StreamWithStates(mpsc::Sender<EventRow>, EvalMemory),
}

/// A headless run of `agent_ref` on `prompt`.
pub struct HeadlessRequest {
    pub platform: Arc<dyn PlatformContext>,
    pub agent_ref: String,
    pub prompt: String,
    pub mode: HeadlessMode,
}

/// `agentic_pipeline::insert_run`'s arguments.
pub struct InsertRun {
    pub run_id: String,
    pub agent_id: String,
    pub question: String,
    pub thread_id: Option<Uuid>,
    pub thinking_mode: Option<String>,
    pub workspace_id: Uuid,
}

/// An analytics run's extension row: `agentic_analytics::AnalyticsRunMeta`,
/// mirrored field for field.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalyticsRunRecord {
    pub run_id: String,
    pub agent_id: String,
    pub spec_hint: Option<Value>,
    pub thinking_mode: Option<String>,
}

/// Thread history turn with analytics-specific `spec_hint`. Out of
/// `agentic_pipeline` (depth agentic-4, B1), which re-exports it.
pub struct ThreadHistoryTurn {
    pub question: String,
    pub answer: String,
    pub spec_hint: Option<serde_json::Value>,
}

/// Start, resume, queue and read analytics runs.
///
/// **A start runs inside the caller's future.** The implementation spawns
/// nothing before it returns, so a caller that stops waiting (a request
/// timeout, a disconnect) drops the start, and its guard marks the run it
/// inserted failed (`agentic_pipeline::START_INTERRUPTED`). A caller that wraps
/// the start in a task-local scope (a custom-app hold) keeps that scope.
#[async_trait]
pub trait AnalyticsRuns: Send + Sync {
    /// `PipelineBuilder::start`. Its error carries the inserted run's id, if
    /// any, and that run is already marked failed.
    async fn start(&self, start: StartAnalytics)
    -> Result<Box<dyn StartedRun>, PipelineStartError>;

    /// `PipelineBuilder::resume`. A failure has already moved the run to
    /// `failed`, so an open stream on it ends.
    async fn resume(&self, resume: ResumeAnalytics) -> Result<Box<dyn StartedRun>, PipelineError>;

    /// `agentic_pipeline::retry::retry_run`: the new run's id.
    async fn retry(
        &self,
        platform: Arc<dyn PlatformContext>,
        workspace_id: Uuid,
        run_id: &str,
    ) -> Result<String, RetryError>;

    /// `agentic_pipeline::queued_run::queue_chat`: the queued run's id.
    async fn queue_chat(
        &self,
        platform: &Arc<dyn PlatformContext>,
        chat: ChatStart,
        requester: Requester,
    ) -> Result<String, QueueChatError>;

    /// `agentic_pipeline::queued_run::check_analytics_agent`.
    async fn check_agent(
        &self,
        platform: &Arc<dyn PlatformContext>,
        agent_id: &str,
    ) -> Result<(), PipelineError>;

    /// `agentic_pipeline::queued_run::seed_queued_analytics_run`: the run, its
    /// analytics extension row and its queue entry, in one transaction.
    async fn seed_queued(&self, run: &QueuedAnalyticsRun) -> Result<(), DbErr>;

    /// `agentic_pipeline::queued_run::memory_merge::run_memory_merge`.
    async fn memory_merge(
        &self,
        platform: &dyn PlatformContext,
        request: &MemoryMergeRequest,
    ) -> Result<MergeOutcome, String>;

    /// `agentic_pipeline::merge_eval_notes`: merge an eval pass's notes file
    /// with `agent_ref`'s model.
    async fn merge_eval_notes(
        &self,
        platform: Arc<dyn PlatformContext>,
        agent_ref: &str,
        notes: &std::path::Path,
    ) -> Result<Option<crate::react::MergeReport>, String>;

    /// The analytics execution stamp a queued attempt takes its run with
    /// (`crate::queued_run::attempt`).
    fn execution_stamp(&self) -> Arc<dyn ExecutionStamp>;

    /// A headless run's answer. Every event row is delivered before this
    /// returns. [`HeadlessMode::Answer`]'s error, a string today, comes back as
    /// [`HeadlessError::Run`], whose `Display` is that string.
    async fn headless(&self, request: HeadlessRequest) -> Result<String, HeadlessError>;

    /// `agentic_pipeline::insert_run`: the run row and its extension row.
    async fn insert_run(&self, run: InsertRun) -> Result<(), DbErr>;

    /// `agentic_pipeline::update_run_done`.
    async fn update_run_done(
        &self,
        run_id: &str,
        answer: &str,
        spec_hint: Option<Value>,
    ) -> Result<(), DbErr>;

    /// `agentic_pipeline::update_run_thinking_mode`.
    async fn update_run_thinking_mode(
        &self,
        run_id: &str,
        thinking_mode: Option<String>,
    ) -> Result<(), DbErr>;

    /// `agentic_pipeline::get_analytics_extension`.
    async fn get_analytics_extension(
        &self,
        run_id: &str,
    ) -> Result<Option<AnalyticsRunRecord>, DbErr>;

    /// `agentic_pipeline::get_analytics_extensions`.
    async fn get_analytics_extensions(
        &self,
        run_ids: &[String],
    ) -> Result<Vec<AnalyticsRunRecord>, DbErr>;

    /// `agentic_pipeline::get_thread_history`.
    async fn get_thread_history(
        &self,
        thread_id: Uuid,
        limit: u64,
    ) -> Result<Vec<ThreadHistoryTurn>, DbErr>;

    /// A run's LLM usage with its cost; `None` for a run that never called a
    /// model (an automation, an airway run, an agent that failed first).
    async fn usage_report(&self, run_id: &str) -> Result<Option<LlmUsageReport>, DbErr>;

    /// [`Self::usage_report`] for a page of runs in one query. A run that
    /// never called a model is absent from the map.
    async fn usage_reports(
        &self,
        run_ids: &[String],
    ) -> Result<std::collections::HashMap<String, LlmUsageReport>, DbErr>;
}
