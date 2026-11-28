//! Analytics on the react runtime: the one place a react run is assembled
//! ([`build_react_run`], shared by the headless and served paths), the run
//! itself ([`run_react`]), and the headless branch that turns its outcome
//! into the FSM's answer-or-error contract.
//!
//! A react run takes its model, thinking and date hint from the same
//! `AgentConfig` readers the FSM's solver uses, so a comparison of the two
//! runtimes runs on one model by construction.

use std::path::Path;
use std::sync::Arc;

use agentic_analytics::AnalyticsEvent;
use agentic_analytics::SemanticCatalog;
use agentic_analytics::airlayer_compat::build_dialect_map;
use agentic_analytics::config::{AgentConfig, AgentRuntime, BuildContext, ConfigError};
use agentic_analytics::react::run::{
    AnswerFinisher, ReactAnalytics, ReactInputs, emit_runtime_selected,
};
use agentic_analytics::react::tools::AnomalyPorts;
use agentic_analytics::react::{WorkspaceFiles, date_hint};
use agentic_core::events::{CoreEvent, Event};
use agentic_core::hub_task::spawn_with_hub;
use agentic_core::react::{Engine, EventSink, PriorTurn, Transcript};
use agentic_llm::LlmEngine;
use agentic_runtime::react::{LoopConfig, LoopOutcome, RunMemory, run_loop};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::headless::{CLARIFYING_QUESTION_PREFIX, EventDestination, HeadlessError};
use crate::platform::PlatformContext;
use crate::react_config::{default_connector, dynamic_hint, engine_config, refuse_unsupported};

/// Everything one react analytics question runs on.
pub(crate) struct ReactRun {
    /// `LlmEngine` in production; tests substitute a scripted engine.
    pub engine: Box<dyn Engine>,
    /// Its `results` are the run's one store: the loop's tools, `chart` and
    /// the [`AnswerFinisher`] all read it.
    pub analytics: ReactAnalytics,
    pub system: String,
    /// A served run that may write notes queues a merge when they overflow
    /// (`queued_run::memory_merge`). `None` elsewhere.
    pub after_done: Option<crate::queued_run::memory_merge::MergeTrigger>,
}

impl ReactRun {
    /// [`ReactAnalytics::with_memory`], keeping `system` in step.
    pub(crate) fn with_memory(mut self, memory: RunMemory) -> Self {
        self.analytics = self.analytics.with_memory(memory);
        self.system = self.analytics.toolset.system_prompt.clone();
        self
    }
}

/// Whether `config` opts into the react runtime. An agent with no
/// `runtime:` key stays on the FSM.
fn runs_react(config: &AgentConfig) -> bool {
    config.runtime == AgentRuntime::React
}

/// Whether a headless entry point may honor an agent's `runtime: react`.
/// Each entry states its own; there is no default, so a new caller has to
/// choose. The pilot is internal and benchmark only: of the headless entries
/// only the eval harness allows it. A served chat honors it where the org's
/// `react_runtime` flag is on (`react_served::decide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReactPolicy {
    /// Honor the `.agentic.yml` opt-in (the eval harness, `oxy dev test`).
    Allow,
    /// Run the FSM whatever the agent asks for (Slack, the health probe).
    Never,
}

/// [`crate::run_agentic_eval`]'s policy: the Workspace Health probe answers on
/// the FSM.
pub(crate) const EVAL_ENTRY_REACT: ReactPolicy = ReactPolicy::Never;
/// [`crate::run_agentic_streaming`]'s policy: Slack answers on the FSM.
pub(crate) const STREAMING_ENTRY_REACT: ReactPolicy = ReactPolicy::Never;
/// [`crate::run_agentic_streaming_with_states`]'s policy: the eval harness is
/// the one entry that runs the react pilot.
pub(crate) const HARNESS_ENTRY_REACT: ReactPolicy = ReactPolicy::Allow;

/// Whether this run goes to the react runtime: the agent opts in and the
/// entry's `policy` allows it. An opt-in the policy refuses is logged, so a
/// react agent answering on the FSM is visible rather than silent.
pub(crate) fn picks_react(config: &AgentConfig, policy: ReactPolicy, agent_ref: &str) -> bool {
    if !runs_react(config) {
        return false;
    }
    match policy {
        ReactPolicy::Allow => true,
        ReactPolicy::Never => {
            tracing::info!(
                agent_ref,
                "agent opts into runtime: react; ignored on this entry point, which runs \
                 the fsm"
            );
            false
        }
    }
}

/// The refusals a react build makes before any model work: a key react does
/// not honor, no database, or a database with no read-only path (or one whose
/// login role the path refuses). The served pick runs the same function on
/// the same context, so an agent it lets through never fails here
/// (`react_served::serves_react`).
pub(crate) async fn preflight(config: &AgentConfig, ctx: &BuildContext) -> Result<(), String> {
    let fail = |e: ConfigError| format!("failed to build agentic solver: {e}");
    refuse_unsupported(config, ctx).map_err(fail)?;
    if ctx.extra_connectors.is_empty() {
        return Err(fail(ConfigError::NoDatabases));
    }
    require_read_only(ctx)?;
    require_read_only_ready(ctx).await
}

/// Assembles a react run from the same inputs the FSM's solver build reads:
/// the context globs, the injected connectors, the semantic files, and the
/// agent's model, thinking and timezone. A run a person can answer: the
/// headless entries and the tests; a served run says
/// ([`build_react_run_for`]).
pub(crate) async fn build_react_run(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    ctx: BuildContext,
    base_dir: &Path,
) -> Result<ReactRun, String> {
    build_react_run_for(platform, config, ctx, base_dir, true).await
}

/// [`build_react_run`] for a run that `can_ask` a person or not. `false`:
/// no `ask_user` in the toolset, so the run never suspends, and a prompt
/// that says to pick the most likely reading and state it
/// (`ReactInputs::can_ask`).
pub(crate) async fn build_react_run_for(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    mut ctx: BuildContext,
    base_dir: &Path,
    can_ask: bool,
) -> Result<ReactRun, String> {
    let fail = |e: ConfigError| format!("failed to build agentic solver: {e}");
    preflight(config, &ctx).await?;
    fill_workspace_id(platform, &mut ctx);
    let catalog = load_catalog(config, &ctx, base_dir).map_err(fail)?;
    if config.semantic_only && catalog.is_none() {
        return Err(
            "semantic_only: true needs a semantic model, and this agent has no views; \
             add views to its context or drop semantic_only"
                .into(),
        );
    }
    let files = WorkspaceFiles::load(base_dir, &config.context, ctx.domain_docs.as_deref())
        .map_err(|e| format!("failed to read the agent's context files: {e}"))?;
    let tz = config.effective_timezone(ctx.timezone).map_err(fail)?;
    let default = default_connector(&ctx);
    let hint = dynamic_hint(
        date_hint(tz),
        &base_dir.display().to_string(),
        catalog.as_deref(),
        &ctx.extra_connectors,
        &default,
    )
    .await;
    let engine = platform.react_engine().unwrap_or_else(|| {
        Box::new(LlmEngine::new(
            config.react_llm_client(&ctx),
            engine_config(config, &ctx, hint),
        ))
    });
    let analytics = ReactAnalytics::new(ReactInputs {
        instructions: config.instructions.clone().unwrap_or_default(),
        default_connector: ctx.extra_default_connector.clone(),
        databases: ctx.extra_connectors,
        catalog,
        files: Arc::new(files),
        semantic_only: config.semantic_only,
        advisor: config.llm.advisor.is_some(),
        preagg: ctx.preagg,
        can_ask,
    });
    let analytics = with_platform_tools(analytics, platform);
    Ok(ReactRun {
        engine,
        system: analytics.toolset.system_prompt.clone(),
        analytics,
        after_done: None,
    })
}

/// `analytics` with the tools the platform's ports power, else unchanged:
/// the metric-tree tools when it has a runner
/// (`PlatformContext::metric_tree_runner`, the one the FSM's served chat
/// attaches), and the anomaly tools when it has that runner and an anomaly
/// store (`PlatformContext::anomaly_store`), scoped to its workspace. The
/// anomaly tools need the runner too: the FSM's executor reads series and runs
/// explains through it, and the FSM offers them only beside the tree tools.
/// Every react host builds here, so a served start, a resume and a headless
/// run get the same tools.
fn with_platform_tools(
    analytics: ReactAnalytics,
    platform: &dyn PlatformContext,
) -> ReactAnalytics {
    let Some(runner) = platform.metric_tree_runner() else {
        return analytics;
    };
    let analytics = analytics.with_metric_tree(runner.clone());
    match platform.anomaly_store() {
        Some(store) => analytics.with_anomalies(AnomalyPorts {
            store,
            runner,
            workspace_id: platform.workspace_id(),
        }),
        None => analytics,
    }
}

/// Stamps the platform's workspace on the run's GenAI attributes when the
/// caller left it unset (a nil id stays unset).
fn fill_workspace_id(platform: &dyn PlatformContext, ctx: &mut BuildContext) {
    if ctx.genai.workspace_id.is_none() {
        let id = platform.workspace_id();
        ctx.genai.workspace_id = Some(id).filter(|id| !id.is_nil()).map(|id| id.to_string());
    }
}

/// Every database the agent reaches must run its queries behind a
/// database-level read-only guarantee
/// (`DatabaseConnector::supports_read_only`): the `query` tool's gate is the
/// fast refusal, not the guarantee. Names are checked in order, so the
/// refusal names the same database every time.
fn require_read_only(ctx: &BuildContext) -> Result<(), String> {
    let mut names: Vec<&String> = ctx.extra_connectors.keys().collect();
    names.sort_unstable();
    match names
        .into_iter()
        .find(|n| !ctx.extra_connectors[*n].supports_read_only())
    {
        Some(name) => Err(format!(
            "runtime: react needs a read-only connection; {name} ({}) has none yet",
            ctx.extra_connectors[name].dialect()
        )),
        None => Ok(()),
    }
}

/// Each database's read-only path must also accept this connection
/// (`DatabaseConnector::read_only_ready`): a Postgres login role that can
/// reach server files would have every query refused, so the run refuses at
/// its start with the reason, before any model call. Checked in name order
/// after [`require_read_only`].
async fn require_read_only_ready(ctx: &BuildContext) -> Result<(), String> {
    let mut names: Vec<&String> = ctx.extra_connectors.keys().collect();
    names.sort_unstable();
    for name in names {
        let connector = &ctx.extra_connectors[name];
        if let Err(e) = connector.read_only_ready().await {
            return Err(format!(
                "runtime: react cannot use {name} ({}): {e}",
                connector.dialect()
            ));
        }
    }
    Ok(())
}

/// The semantic catalog over the agent's `context:` semantic files, compiled
/// with the dialects of the injected connectors (the FSM's default-connector
/// rule). `None` when the globs reach no semantic file.
pub(crate) fn load_catalog(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<Option<Arc<SemanticCatalog>>, ConfigError> {
    let resolved = config.resolve_context(base_dir)?;
    if resolved.semantic_files.is_empty() {
        return Ok(None);
    }
    let dialects = build_dialect_map(&ctx.extra_connectors, &default_connector(ctx));
    let catalog = SemanticCatalog::load_files(&resolved.semantic_files, dialects)
        .map_err(ConfigError::SemanticError)?;
    Ok(Some(Arc::new(catalog)))
}

/// Runs one question: `RuntimeSelected` first, then the loop, whose
/// done hook ([`AnswerFinisher`]) emits `AnswerResult` before `done`. On
/// `Done` the answer text comes back with its citation markers stripped.
pub(crate) async fn run_react(
    run: ReactRun,
    run_id: String,
    prior: Vec<PriorTurn>,
    question: String,
    ev: EventSink,
    cancel: CancellationToken,
) -> LoopOutcome {
    emit_runtime_selected(&ev).await;
    let transcript = Transcript::seeded(run.system.clone(), &prior, question);
    let cfg = loop_config(&run, run_id);
    let toolset = &run.analytics.toolset;
    run_loop(&*run.engine, toolset, transcript, &cfg, &ev, &cancel).await
}

/// The loop's config for `run`: its budgets and result store, with the
/// [`AnswerFinisher`] done hook. Shared by a start and a resume, so a resumed
/// run finishes its answer the same way.
pub(crate) fn loop_config(run: &ReactRun, run_id: String) -> LoopConfig {
    LoopConfig {
        budgets: run.analytics.budgets.clone(),
        run_id,
        results: run.analytics.results.clone(),
        on_done: Some(Arc::new(AnswerFinisher {
            results: run.analytics.results.clone(),
        })),
        nudge: run.analytics.nudge.clone(),
        reflect: run.analytics.reflect.clone(),
    }
}

/// A runtime row as the event the FSM's consumers read: the payload re-tagged
/// with its type, tried as a [`CoreEvent`] and then as an
/// [`AnalyticsEvent`]. The loop's own `react_*` rows have no FSM shape.
pub(crate) fn row_to_event(event_type: &str, payload: &Value) -> Option<Event<AnalyticsEvent>> {
    if event_type.starts_with("react_") {
        return None;
    }
    let mut tagged = payload.as_object().cloned().unwrap_or_default();
    tagged.insert("event_type".into(), Value::String(event_type.to_string()));
    let tagged = Value::Object(tagged);
    if let Ok(core) = serde_json::from_value::<CoreEvent>(tagged.clone()) {
        return Some(Event::Core(core));
    }
    match serde_json::from_value::<AnalyticsEvent>(tagged) {
        Ok(domain) => Some(Event::Domain(domain)),
        Err(e) => {
            // A runtime row with no FSM shape: payload drift, made visible.
            tracing::warn!(event_type, error = %e, "react row matches no FSM event; dropped");
            None
        }
    }
}

/// The headless branch: build the run, add the eval's `memory` (the only
/// place a run gets memory), then [`run_react_headless`].
pub(crate) async fn run_headless(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    mut ctx: BuildContext,
    run: (&str, &Path, &EvalMemory),
    prompt: String,
    destination: EventDestination,
) -> Result<String, HeadlessError> {
    let (agent_ref, base_dir, memory) = run;
    ctx.genai.agent_name = Some(agent_ref.to_string());
    let mut run = build_react_run(platform, config, ctx, base_dir)
        .await
        .map_err(HeadlessError::Run)?;
    if !memory.is_off() {
        run = run.with_memory(memory.load().await.map_err(HeadlessError::Run)?);
    }
    run_react_headless(run, prompt, destination).await
}

/// Runs `run` with no prior turns, pumping its rows into `destination`, and
/// maps the outcome to the FSM's headless contract.
pub(crate) async fn run_react_headless(
    run: ReactRun,
    prompt: String,
    destination: EventDestination,
) -> Result<String, HeadlessError> {
    let (tx, rx) = tokio::sync::mpsc::channel::<(String, Value)>(256);
    let pump = spawn_with_hub(pump_rows(rx, destination));
    let run_id = uuid::Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();
    let outcome = run_react(run, run_id, Vec::new(), prompt, tx, cancel).await;
    // Every sender is gone once `run_react` returns, so the pump drains
    // what is left and ends: the caller's sink holds every row on return.
    if let Err(e) = pump.await {
        tracing::warn!(error = %e, "react event pump ended abnormally");
    }
    headless_result(outcome)
}

pub(crate) fn headless_result(outcome: LoopOutcome) -> Result<String, HeadlessError> {
    match outcome {
        LoopOutcome::Done { answer } => Ok(answer.text),
        LoopOutcome::Suspended { question, .. } => Err(HeadlessError::Run(format!(
            "{CLARIFYING_QUESTION_PREFIX}{question}"
        ))),
        LoopOutcome::Failed { message } => Err(HeadlessError::Run(message)),
        // Unreachable today: the headless token is never cancelled.
        LoopOutcome::Cancelled => Err(HeadlessError::Run("cancelled".into())),
        LoopOutcome::Refused { reason } => Err(HeadlessError::Run(reason)),
    }
}

/// Always drains `rx` (the loop awaits each send), forwarding what maps to an
/// FSM event. Forwarding is `try_send`, as for the FSM's pump: a full or
/// closed sink never stalls the run.
async fn pump_rows(
    mut rx: tokio::sync::mpsc::Receiver<(String, Value)>,
    destination: EventDestination,
) {
    let sink = match destination {
        EventDestination::Drain => None,
        EventDestination::Forward(s) | EventDestination::ForwardWithStates(s) => Some(s),
    };
    while let Some((event_type, payload)) = rx.recv().await {
        let Some(sink) = &sink else { continue };
        let Some(ev) = row_to_event(&event_type, &payload) else {
            continue;
        };
        if let Err(tokio::sync::mpsc::error::TrySendError::Full(_)) = sink.try_send(ev) {
            tracing::warn!("agentic event sink full; dropping event");
        }
    }
}

#[path = "react_memory.rs"]
pub(crate) mod memory;
use memory::EvalMemory;

#[cfg(test)]
#[path = "react_run_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "react_metric_tree_tests.rs"]
mod metric_tree_tests;

#[cfg(test)]
#[path = "react_anomaly_tests.rs"]
mod anomaly_tests;
