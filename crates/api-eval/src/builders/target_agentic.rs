//! Eval target on the agentic path — the "run the target agent" step of the
//! eval harness, with no old-executor scaffolding.
//!
//! Uses **none** of the old-executor's pipeline machinery — no `Executable`,
//! `execute_with_handler`, `OutputContainer` / `OutputGetter`, or
//! `EventHandler` / `writer`. See `internal-docs/old-executor-retirement.md`.
//!
//! Why the target step reduces to answer text + duration + token usage:
//!   1. The agent runs via `agentic_pipeline::run_agentic_streaming` directly.
//!   2. For a `.test.yml` agentic target `eval.rs` sets `task_ref: None`, and a
//!      single text answer carries no `relevant_contexts` / `references`.
//!   3. The correctness judge (`solver::run_solver` via `render_correctness_prompt`)
//!      reads only `TargetOutput.output` (+ `task_description` on the *expected*
//!      side) — it never touches `relevant_contexts` / `references`.
//!
//! `TargetOutput` is still imported from `oxy::exec_types`; relocating that
//! data type out of the old executor is a later (Tier-C) step.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use agentic_analytics::AnalyticsEvent;
use agentic_core::events::{CoreEvent, Event as AgenticEvent};
use agentic_ports::drivers::{EventRow, HeadlessMode, HeadlessRequest};
use agentic_ports::eval_memory::EvalMemory;
use oxy::adapters::workspace::manager::WorkspaceManager;
use oxy::exec_types::{RunObserved, TargetOutput};
use oxy_shared::errors::OxyError;
use tokio::sync::mpsc;

use super::EvalRun;
use super::observed::{Observer, clarifying_question};
use super::reflect_phase::{self, ReflectPhase};
use super::run_timing::{TimingAccumulator, source_name};
use super::types::AgenticInput;

/// Run one eval target agent and produce its [`TargetOutput`], on the agentic
/// path with zero old-executor scaffolding. Returns a single-element `Vec`
/// (one target run → one output) that `run_generator` pairs with its expected
/// answer.
pub(super) async fn run_target(
    run: &EvalRun,
    input: AgenticInput,
) -> Result<Vec<TargetOutput>, OxyError> {
    let start = Instant::now();
    if run.reads_working_copy() {
        check_target_in_working_copy(&run.workspace, &input.config_path).await?;
    }
    let platform: Arc<dyn agentic_ports::platform::PlatformContext> = run.project_ctx();

    // Capture token usage straight off the agentic event stream — no
    // `EventKind::Usage` round-trip, no `UsageAccumulatorHandler`, no writer.
    // Each event is stamped with its receipt instant for the timing breakdown.
    // The port streams each event as its `(event_type, payload)` row; the
    // consumer reads it back as the analytics event it was.
    let (event_tx, event_rx) = mpsc::channel::<EventRow>(256);
    let run_start = Instant::now();
    let usage_consumer = spawn_event_consumer(event_rx, run_start);

    let request = HeadlessRequest {
        platform,
        agent_ref: input.config_path.clone(),
        prompt: input.prompt,
        mode: HeadlessMode::StreamWithStates(
            event_tx,
            target_memory(run.reads_working_copy(), |k| std::env::var_os(k)),
        ),
    };
    // `StreamWithStates`' error is `HeadlessError::Run`, whose text is the
    // string `run_agentic_streaming_with_states` returned.
    let result = (run.analytics().headless(request).await).map_err(|e| e.to_string());
    let (answer_text, asked) = answer_or_question(result)?;
    let run_end = Instant::now();

    let (usage, timing, reflect, observer) = consumed(usage_consumer).await?;
    // A memory reflection is not the answer's: its time comes off the run.
    let answer_end = reflect.as_ref().map_or(run_end, |r| r.start);
    let reflect = reflect.map(|r| r.finish(run_end));

    let mut out = build_target_output(
        answer_text,
        answer_end.duration_since(start).as_secs_f64() * 1000.0,
        usage.input_tokens,
        usage.output_tokens,
    );
    out.final_sql = usage.final_sql;
    out.llm_rounds = usage.llm_rounds;
    out.runtime = usage.runtime;
    out.model = usage.model;
    out.observed = Some(RunObserved {
        asked_user: asked,
        ..observer.finish(usage.answer_source.clone())
    });
    let mut timing = timing.finish(answer_end);
    timing.answer_source = usage.answer_source;
    timing.reflect = reflect;
    out.timing = Some(timing);
    Ok(vec![out])
}

/// The run's answer text, or the clarifying question it stopped on (as both
/// the text and the question): a suspended run is graded, not an error. Any
/// other failure is the run's error.
fn answer_or_question(
    result: Result<String, String>,
) -> Result<(String, Option<String>), OxyError> {
    match result {
        Ok(text) => Ok((text, None)),
        Err(e) => match clarifying_question(&e) {
            Some(question) => Ok((question.to_string(), Some(question.to_string()))),
            None => Err(OxyError::RuntimeError(e)),
        },
    }
}

/// [`eval_memory`] for `oxy test` (`working_copy`) only: an eval the server
/// runs reads a shared context and never gets memory, whatever its env says,
/// so no org's notes land in a local file.
pub(super) fn target_memory(
    working_copy: bool,
    var: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> EvalMemory {
    if working_copy {
        eval_memory(var)
    } else {
        EvalMemory::default()
    }
}

/// Notes file a react target reads (`OXY_EVAL_MEMORY_READ`) and appends to
/// (`OXY_EVAL_MEMORY_WRITE`): the memory eval's switch. A cold pass sets only
/// the write file, a warm pass only the read file. Unset or empty: no memory.
fn eval_memory(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> EvalMemory {
    let path = |k| {
        var(k)
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    };
    EvalMemory {
        read: path("OXY_EVAL_MEMORY_READ"),
        write: path("OXY_EVAL_MEMORY_WRITE"),
    }
}

/// `oxy test` only: a target outside the workspace fails with this message.
/// The run itself takes the workspace-relative ref and reads it through
/// `ConfigManager::agent_by_ref`, like every other agent run, so the server
/// (which holds no working copy) skips this.
async fn check_target_in_working_copy(
    workspace: &WorkspaceManager<oxy::config::WorkingCopy>,
    config_path: &str,
) -> Result<(), OxyError> {
    workspace
        .config_manager
        .resolve_file(config_path)
        .await
        .map(|_| ())
        .map_err(|e| {
            OxyError::ConfigurationError(format!(
                "Failed to resolve agentic config path '{config_path}': {e}"
            ))
        })
}

type Consumed = (RunUsage, TimingAccumulator, Option<ReflectPhase>, Observer);

/// Drain the run's event stream, stamping each event with its receipt instant.
/// From a memory reflection's start on, events count to the [`ReflectPhase`],
/// except the answer's `AnswerResult`.
///
/// Fails closed: a row that does not read back as an analytics event would
/// leave the score short of an event it should have seen, so the consumer
/// keeps draining (the run is not held up) and then answers with the first
/// such row's `event_type`, which fails the case ([`unscored`]).
fn spawn_event_consumer(
    mut event_rx: mpsc::Receiver<EventRow>,
    run_start: Instant,
) -> tokio::task::JoinHandle<Result<Consumed, String>> {
    tokio::spawn(async move {
        let mut usage = RunUsage::default();
        let mut timing = TimingAccumulator::new(run_start);
        let mut reflect: Option<ReflectPhase> = None;
        let mut observer = Observer::default();
        let mut undecodable: Option<String> = None;
        while let Some((event_type, payload)) = event_rx.recv().await {
            let now = Instant::now();
            let Ok(ev) = AgenticEvent::<AnalyticsEvent>::from_row(&event_type, &payload) else {
                // The type only: a decode error can quote the payload.
                tracing::warn!(%event_type, "eval: an event row did not read back");
                undecodable.get_or_insert(event_type);
                continue;
            };
            if undecodable.is_some() {
                continue;
            }
            if reflect.is_none() && reflect_phase::starts(&ev) {
                reflect = Some(ReflectPhase::new(now));
            }
            match reflect.as_mut() {
                Some(r) => {
                    r.observe(&ev);
                    usage.observe_runtime_and_answer(&ev);
                }
                None => {
                    timing.observe(now, &ev);
                    usage.observe(&ev);
                    observer.observe(&ev);
                }
            }
        }
        match undecodable {
            Some(event_type) => Err(event_type),
            None => Ok((usage, timing, reflect, observer)),
        }
    })
}

/// What the consumer read, once it has drained: its join error, or the case's
/// error when a row did not read back ([`unscored`]).
async fn consumed(
    consumer: tokio::task::JoinHandle<Result<Consumed, String>>,
) -> Result<Consumed, OxyError> {
    consumer
        .await
        .map_err(|e| OxyError::RuntimeError(format!("usage consumer join: {e}")))?
        .map_err(unscored)
}

/// The case's error when one of its run's events did not read back: named by
/// the event's type, never scored on what was left.
fn unscored(event_type: String) -> OxyError {
    OxyError::RuntimeError(format!(
        "eval: the run's `{event_type}` event did not read back as an analytics event, \
         so this case is not scored"
    ))
}

/// What the target step reads off the event stream besides timing.
struct RunUsage {
    input_tokens: i32,
    output_tokens: i32,
    final_sql: Option<String>,
    llm_rounds: u32,
    /// What the run's `RuntimeSelected` event names: the harness sends one on
    /// either runtime (`react` or `fsm`), so this is the runtime that ran,
    /// not a default. `None` only for a stream that never said.
    runtime: Option<String>,
    /// The model of the first `LlmEnd` that names one.
    model: Option<String>,
    /// An `AnswerResult` fixed `final_sql`; later queries no longer replace it.
    sql_pinned: bool,
    /// The source of the execution whose SQL is `final_sql`.
    answer_source: Option<String>,
    /// Source of each successful execution's SQL, so a react `AnswerResult`
    /// (which carries only the SQL) finds the source of the result it cites.
    sql_sources: HashMap<String, &'static str>,
}

impl Default for RunUsage {
    fn default() -> Self {
        Self {
            input_tokens: 0,
            output_tokens: 0,
            final_sql: None,
            llm_rounds: 0,
            runtime: None,
            model: None,
            sql_pinned: false,
            answer_source: None,
            sql_sources: HashMap::new(),
        }
    }
}

impl RunUsage {
    fn observe(&mut self, ev: &AgenticEvent<AnalyticsEvent>) {
        let react = self.runtime.as_deref() == Some("react");
        let (di, dobj) = usage_delta(ev, react);
        if let AgenticEvent::Core(CoreEvent::LlmEnd { model, .. }) = ev
            && self.model.is_none()
            && !model.is_empty()
        {
            self.model = Some(model.clone());
        }
        self.input_tokens = self.input_tokens.saturating_add(di);
        self.output_tokens = self.output_tokens.saturating_add(dobj);
        self.observe_runtime_and_answer(ev);
        self.observe_query_source(ev);
        if !self.sql_pinned {
            last_successful_sql(ev, &mut self.final_sql);
        }
        self.llm_rounds += count_llm_round(ev);
    }

    /// `RuntimeSelected` names the runtime; `AnswerResult` (which follows the core
    /// `Done`) is the react run's own answer SQL and pins `final_sql`.
    fn observe_runtime_and_answer(&mut self, ev: &AgenticEvent<AnalyticsEvent>) {
        match ev {
            AgenticEvent::Domain(AnalyticsEvent::RuntimeSelected { runtime }) => {
                self.runtime = Some(runtime.clone());
            }
            AgenticEvent::Domain(AnalyticsEvent::AnswerResult { sql, .. }) => {
                self.final_sql = Some(sql.clone());
                self.sql_pinned = true;
                self.answer_source = self.sql_sources.get(sql).map(|s| s.to_string());
            }
            _ => {}
        }
    }

    /// A successful execution records its SQL's source; until an `AnswerResult`
    /// pins `final_sql`, the latest one is the answer's source (as for `final_sql`).
    fn observe_query_source(&mut self, ev: &AgenticEvent<AnalyticsEvent>) {
        if let AgenticEvent::Domain(AnalyticsEvent::QueryExecuted {
            query,
            success: true,
            source,
            ..
        }) = ev
        {
            let name = source_name(*source);
            self.sql_sources.insert(query.clone(), name);
            if !self.sql_pinned {
                self.answer_source = Some(name.to_string());
            }
        }
    }
}

/// Per-event token delta `(input, output)` — the same match arms target.rs uses,
/// extracted so it is unit-testable without a live pipeline.
///
/// The FSM reports input on `LlmStart.prompt_tokens` (its `LlmEnd.input_tokens` is 0).
/// A react run reports the provider's uncached input on `LlmEnd.input_tokens`; its
/// `LlmStart` size is a characters/4 estimate and is not counted.
fn usage_delta(ev: &AgenticEvent<AnalyticsEvent>, react: bool) -> (i32, i32) {
    if let AgenticEvent::Core(core) = ev {
        match core {
            CoreEvent::LlmStart { prompt_tokens, .. } if !react => (*prompt_tokens as i32, 0),
            CoreEvent::LlmEnd {
                input_tokens,
                output_tokens,
                ..
            } => (*input_tokens as i32, *output_tokens as i32),
            _ => (0, 0),
        }
    } else {
        (0, 0)
    }
}

/// Remember the SQL of the latest successful `QueryExecuted`; failures leave the slot alone.
fn last_successful_sql(ev: &AgenticEvent<AnalyticsEvent>, slot: &mut Option<String>) {
    if let AgenticEvent::Domain(AnalyticsEvent::QueryExecuted {
        query,
        success: true,
        ..
    }) = ev
    {
        *slot = Some(query.clone());
    }
}

/// 1 for an `LlmStart` event, else 0.
fn count_llm_round(ev: &AgenticEvent<AnalyticsEvent>) -> u32 {
    matches!(ev, AgenticEvent::Core(CoreEvent::LlmStart { .. })) as u32
}

/// Build the `TargetOutput` the correctness judge consumes. For the agentic
/// `.test.yml` path this is exactly what the old `OutputContainer::Single` arm
/// produced: the answer text, no task_description, and empty context/refs.
fn build_target_output(
    answer_text: String,
    duration_ms: f64,
    input_tokens: i32,
    output_tokens: i32,
) -> TargetOutput {
    TargetOutput {
        output: answer_text,
        task_description: None,
        relevant_contexts: vec![],
        references: vec![],
        duration_ms,
        input_tokens,
        output_tokens,
        final_sql: None,
        llm_rounds: 0,
        timing: None,
        runtime: None,
        model: None,
        observed: None,
        expect: None,
    }
}

#[cfg(test)]
#[path = "target_agentic_tests.rs"]
mod tests;
