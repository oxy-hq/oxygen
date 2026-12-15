//! Analytics on the react runtime: the one place a react run is assembled
//! ([`build_react_run_for`], shared by the headless and served paths), the run
//! itself ([`run_react`]), and the headless branch that turns its outcome
//! into the FSM's answer-or-error contract.
//!
//! A react run takes its model, thinking and date hint from the same
//! `AgentConfig` readers the FSM's solver uses, so a comparison of the two
//! runtimes runs on one model by construction.

use std::path::Path;
use std::sync::Arc;

use agentic_analytics::AnalyticsEvent;
use agentic_analytics::config::{AgentConfig, AgentRuntime, BuildContext, ConfigError};
use agentic_analytics::react::date_hint;
use agentic_analytics::react::run::{
    AnswerFinisher, ReactAnalytics, ReactInputs, emit_runtime_selected,
};
use agentic_analytics::react::tools::AnomalyPorts;
use agentic_core::events::{CoreEvent, Event};
use agentic_core::hub_task::spawn_with_hub;
use agentic_core::react::{Engine, EventSink, PriorTurn, Transcript};
use agentic_llm::LlmEngine;
use agentic_runtime::react::{
    LoopConfig, LoopOutcome, MEMORY_TOOLS, RunMemory, notes_listed, notes_section, run_loop,
};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::fsm_fallback::{self, Entry, Fallback, Reason, Refusal, Site};
use crate::headless::{CLARIFYING_QUESTION_PREFIX, EventDestination, HeadlessError};
use crate::platform::PlatformContext;
use crate::react_config::{
    IgnoredKey, default_connector, dynamic_hint, engine_config, ignored_keys, on_anthropic,
    warn_ignored,
};
use crate::react_context;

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
    /// The `analytics.run` root a served run's loop runs inside
    /// (`react_served::observed`), so its spans and its metric records share
    /// one workspace-stamped trace. `Span::none()` elsewhere: a headless run
    /// opens no root, as the FSM's headless run opens none.
    pub span: tracing::Span,
    /// What the run's inference spans leave out (`TraceRedaction`), shared
    /// with its engine's client: [`Self::with_memory`] adds the requester's
    /// notes. The model is still sent them.
    pub trace: agentic_llm::TraceRedaction,
    /// The agent's keys this run ignores ([`ignored_keys`]), already logged
    /// by the build; a served start records them on the run's metadata
    /// (`react_served::start`).
    pub ignored: Vec<IgnoredKey>,
}

impl ReactRun {
    /// [`ReactAnalytics::with_memory`], keeping `system` in step. The spans
    /// record the notes section as `[memory notes omitted: N]` and no
    /// `remember` / `forget` arguments: the notes are the requester's.
    pub(crate) fn with_memory(mut self, memory: RunMemory) -> Self {
        omit_notes(&self.trace, &memory);
        self.analytics = self.analytics.with_memory(memory);
        self.system = self.analytics.toolset.system_prompt.clone();
        self
    }
}

/// Tells `trace` to leave `memory`'s notes out of the spans: the section the
/// prompt lists, replaced by a marker that counts them, and, when the run can
/// write notes, the memory tools' arguments.
pub(crate) fn omit_notes(trace: &agentic_llm::TraceRedaction, memory: &RunMemory) {
    if let Some(section) = notes_section(&memory.notes) {
        let marker = format!("[memory notes omitted: {}]", notes_listed(&memory.notes));
        trace.omit_text(section, marker);
    }
    if memory.writes.is_some() {
        MEMORY_TOOLS.iter().for_each(|t| trace.omit_tool_args(t));
    }
}

/// Whether `config` says `runtime: react`. Read only to log an opt-in a
/// flagged entry does not honor; the harness reads the key in
/// [`harness_pick`].
fn runs_react(config: &AgentConfig) -> bool {
    config.runtime == Some(AgentRuntime::React)
}

/// Whether a headless entry point may run react, and on what. Each entry
/// states its own; there is no default, so a new caller has to choose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReactPolicy {
    /// The eval harness (`oxy test`, the eval route): the agent's `runtime:`
    /// key decides, and no flag ([`harness_pick`]). React is the default;
    /// `ask_user` stays, because the harness grades a run that asked
    /// ([`CLARIFYING_QUESTION_PREFIX`]).
    Harness,
    /// Follow the org's `react_runtime` flag, as a served chat does
    /// (`react_served::picks_served`), whatever the agent's `runtime:` key
    /// says. The run has no person to ask, so it gets no `ask_user`; an agent
    /// react cannot serve runs on the FSM, with the reason logged (Slack, the
    /// Workspace Health probe). It names the entry its FSM runs are counted
    /// under ([`fsm_fallback`]).
    Flag(Entry),
}

impl ReactPolicy {
    /// The entry this policy's FSM runs are counted under.
    fn entry(self) -> Entry {
        match self {
            Self::Harness => Entry::Harness,
            Self::Flag(entry) => entry,
        }
    }
}

/// [`crate::run_agentic_eval`]'s policy: the Workspace Health probe follows
/// the flag, with no person to ask.
pub(crate) const EVAL_ENTRY_REACT: ReactPolicy = ReactPolicy::Flag(Entry::Health);
/// [`crate::run_agentic_streaming`]'s policy: Slack follows the flag. A Slack
/// run has no run row to park and no path that takes a thread reply as an
/// answer, so it gets no `ask_user` either.
pub(crate) const STREAMING_ENTRY_REACT: ReactPolicy = ReactPolicy::Flag(Entry::Slack);
/// [`crate::run_agentic_streaming_with_states`]'s policy: the eval harness
/// reads the agent's `runtime:` key, react by default.
pub(crate) const HARNESS_ENTRY_REACT: ReactPolicy = ReactPolicy::Harness;

/// How a headless run that [`picks_react`] sends to react is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeadlessReact {
    /// A person can answer `ask_user` ([`build_react_run_for`]). Only the
    /// harness: its clarifying question is graded.
    pub can_ask: bool,
    /// An agent the react build would refuse runs on the FSM instead
    /// ([`preflight`]), as a served chat does: under the flag, and on the
    /// harness for an agent with no `runtime:` key. An explicit
    /// `runtime: react` asked for react, so the harness reports its refusal.
    /// A key react ignores is no refusal: the agent runs on react without it.
    pub falls_back: bool,
}

/// The harness's pick from the agent's `runtime:` key alone:
///
/// | `runtime:` | runs on | a preflight refusal |
/// |---|---|---|
/// | unset | react | falls back to the FSM, counted with its reason |
/// | `react` | react | is the run's error |
/// | `fsm` | the FSM, counted as `agent_runtime_fsm` | - |
fn harness_pick(config: &AgentConfig) -> Option<HeadlessReact> {
    let falls_back = match config.runtime {
        Some(AgentRuntime::Fsm) => return None,
        Some(AgentRuntime::React) => false,
        None => true,
    };
    Some(HeadlessReact {
        can_ask: true,
        falls_back,
    })
}

/// Whether this headless run goes to react under the entry's `policy`, and
/// how. `Harness`: the agent's key ([`harness_pick`]). `Flag`: the org's flag
/// is on. An opt-in a flagged entry does not run on react is logged, so a
/// react agent answering on the FSM is visible rather than silent.
pub(crate) async fn picks_react(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    policy: ReactPolicy,
    agent_ref: &str,
) -> Option<HeadlessReact> {
    let picked = match policy {
        ReactPolicy::Harness => harness_pick(config),
        ReactPolicy::Flag(_) => {
            let on = crate::react_served::picks_served(platform, agent_ref, false).await;
            on.then_some(HeadlessReact {
                can_ask: false,
                falls_back: true,
            })
        }
    };
    if picked.is_none() {
        count_unpicked(platform, policy, agent_ref);
    }
    if picked.is_none() && runs_react(config) {
        tracing::info!(
            agent_ref,
            "agent opts into runtime: react; the org's react_runtime flag is off, so this \
             entry runs the fsm"
        );
    }
    picked
}

/// Counts a headless run [`picks_react`] did not send to react: the
/// harness's agent says `runtime: fsm`; a flagged entry's flag is off.
fn count_unpicked(platform: &dyn PlatformContext, policy: ReactPolicy, agent: &str) {
    let fallback = match policy {
        ReactPolicy::Harness => Fallback::because(Reason::AgentRuntimeFsm),
        ReactPolicy::Flag(_) => Fallback::because(Reason::FlagOff),
    };
    let site = Site {
        entry: policy.entry(),
        agent,
        run_id: None,
    };
    fsm_fallback::emit(platform, site, &fallback);
}

/// Counts a headless run that falls back after [`refusal`]: a flagged entry,
/// or the harness on an agent with no `runtime:` key.
pub(crate) fn count_refused(
    platform: &dyn PlatformContext,
    policy: ReactPolicy,
    agent: &str,
    refused: &Refusal,
) {
    let site = Site {
        entry: policy.entry(),
        agent,
        run_id: None,
    };
    fsm_fallback::emit(platform, site, &Fallback::refused_on(platform, refused));
}

/// The refusals a react build makes before any model work: no database,
/// `semantic_only` with no semantic model under `base_dir`
/// ([`require_views`]), or a database with no read-only path (or one whose
/// login role the path refuses). A key react does not honor is not refused:
/// the build ignores it and logs it ([`ignored_keys`]). The served pick runs
/// the same function on the same context, and a start it lets through builds
/// on that checked context without running it again
/// (`react_served::serves_react`, [`build_react_run_checked`]).
pub(crate) async fn preflight(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<(), String> {
    refusal(config, ctx, base_dir).await.map_err(String::from)
}

/// [`preflight`], typed: the case a fallback's reason is read from
/// ([`crate::fsm_fallback::Fallback::refused`]).
pub(crate) async fn refusal(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<(), Refusal> {
    if ctx.extra_connectors.is_empty() {
        return Err(Refusal::NoDatabases);
    }
    require_views(config, ctx, base_dir)?;
    require_read_only(ctx)?;
    require_read_only_ready(ctx).await
}

/// Assembles a react run from the same inputs the FSM's solver build reads:
/// the context globs, the injected connectors, the semantic files, and the
/// agent's model, thinking and timezone. A run a person can answer (the
/// tests); a served run and a headless one say ([`build_react_run_for`]).
#[cfg(test)]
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
    preflight(config, &ctx, base_dir).await?;
    build_react_run_checked(platform, config, ctx, base_dir, can_ask).await
}

/// [`build_react_run_for`] for a caller that has already run [`preflight`]
/// on this same `ctx` and seen it pass (the served start's check, the
/// headless pick under the flag), so the read-only readiness round trips run
/// once per run, not twice. The context, catalog and files come from
/// `ctx.resolved_context` and the per-revision cache where they can
/// ([`react_context::load`]).
pub(crate) async fn build_react_run_checked(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    mut ctx: BuildContext,
    base_dir: &Path,
    can_ask: bool,
) -> Result<ReactRun, String> {
    let fail = |e: ConfigError| format!("failed to build agentic solver: {e}");
    fill_workspace_id(platform, &mut ctx);
    let (ignored, advisor) = ignored_and_advisor(platform, config, &ctx, base_dir);
    let react_context::Loaded { catalog, files } =
        react_context::load(config, &ctx, base_dir).await?;
    let tz = config.effective_timezone(ctx.timezone).map_err(fail)?;
    let default = default_connector(&ctx);
    let hint = dynamic_hint(
        date_hint(tz),
        &format!("{}|{}", platform.workspace_id(), base_dir.display()),
        catalog.as_deref(),
        &ctx.extra_connectors,
        &default,
    )
    .await;
    let trace = ctx.genai.redact.clone();
    let engine = platform.react_engine().unwrap_or_else(|| {
        // The concrete client the engine drives (domain R7: analytics returns
        // only its spec).
        let client = crate::run_llm::client(platform, &config.react_client_spec(&ctx))
            .with_genai_context(ctx.genai.clone());
        Box::new(LlmEngine::new(client, engine_config(config, &ctx, hint)))
    });
    let analytics = ReactAnalytics::new(ReactInputs {
        instructions: config.instructions.clone().unwrap_or_default(),
        default_connector: ctx.extra_default_connector.clone(),
        databases: ctx.extra_connectors,
        catalog,
        files,
        semantic_only: config.semantic_only,
        advisor,
        preagg: ctx.preagg,
        can_ask,
    });
    let analytics = with_platform_tools(analytics, platform);
    Ok(ReactRun {
        engine,
        system: analytics.toolset.system_prompt.clone(),
        analytics,
        after_done: None,
        span: tracing::Span::none(),
        trace,
        ignored,
    })
}

/// The keys this build ignores ([`ignored_keys`]), logged once here
/// ([`warn_ignored`]), and whether it declares the advisor: only where its
/// provider runs it, since elsewhere `llm.advisor` is an ignored key and the
/// prompt must not tell the model to call it.
fn ignored_and_advisor(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> (Vec<IgnoredKey>, bool) {
    let preview = crate::platform::preview::is_preview(platform);
    let ignored = ignored_keys(config, ctx, base_dir, preview);
    warn_ignored(ctx.genai.agent_name.as_deref().unwrap_or(""), &ignored);
    let advisor = config.llm.advisor.is_some() && on_anthropic(config, ctx);
    (ignored, advisor)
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

/// Why a `semantic_only` agent with no semantic model is refused.
pub(crate) const NO_VIEWS: &str = "semantic_only: true needs a semantic model, and this agent has no \
                        views; add views to its context or drop semantic_only";

/// A `semantic_only` agent must reach a semantic file: with none, its query
/// tool could answer nothing. Checked in [`preflight`], so under the flag an
/// agent whose model lives in a vendor engine (`semantic_engine`, which react
/// ignores) falls back to the FSM rather than failing. The rule is
/// [`react_context::catalog_of`]'s `None` (no semantic file), read without
/// compiling; a `context:` that does not resolve is left to the build to
/// report.
fn require_views(config: &AgentConfig, ctx: &BuildContext, base_dir: &Path) -> Result<(), Refusal> {
    if !config.semantic_only {
        return Ok(());
    }
    match react_context::resolved(config, ctx, base_dir) {
        Ok(resolved) if resolved.semantic_files.is_empty() => Err(Refusal::NoViews),
        _ => Ok(()),
    }
}

/// Every database the agent reaches must run its queries behind a
/// database-level read-only guarantee
/// (`DatabaseConnector::supports_read_only`): the `query` tool's gate is the
/// fast refusal, not the guarantee. Names are checked in order, so the
/// refusal names the same database every time.
fn require_read_only(ctx: &BuildContext) -> Result<(), Refusal> {
    let mut names: Vec<&String> = ctx.extra_connectors.keys().collect();
    names.sort_unstable();
    match names
        .into_iter()
        .find(|n| !ctx.extra_connectors[*n].supports_read_only())
    {
        Some(name) => Err(Refusal::NoReadOnly {
            name: name.clone(),
            dialect: ctx.extra_connectors[name].dialect().to_string(),
        }),
        None => Ok(()),
    }
}

/// Each database's read-only path must also accept this connection
/// (`DatabaseConnector::read_only_ready`): a Postgres login role that can
/// reach server files would have every query refused, so the run refuses at
/// its start with the reason, before any model call. Checked after
/// [`require_read_only`]. The probes run at once, each a round trip to its
/// own database, but the refusal names the first failing database in name
/// order, so it is the same database every time whichever probe answers
/// first.
async fn require_read_only_ready(ctx: &BuildContext) -> Result<(), Refusal> {
    let mut names: Vec<&String> = ctx.extra_connectors.keys().collect();
    names.sort_unstable();
    let probes = names
        .iter()
        .map(|name| ctx.extra_connectors[*name].read_only_ready());
    let answers = futures::future::join_all(probes).await;
    match names.into_iter().zip(answers).find(|(_, a)| a.is_err()) {
        Some((name, Err(e))) => Err(Refusal::NotReady {
            name: name.clone(),
            dialect: ctx.extra_connectors[name].dialect().to_string(),
            error: e.to_string(),
        }),
        _ => Ok(()),
    }
}

/// The semantic catalog over the agent's `context:` semantic files, compiled
/// with the dialects of the injected connectors (the FSM's default-connector
/// rule). `None` when the globs reach no semantic file. The build's own step
/// is [`react_context::load`]; this is it alone, on this thread.
#[cfg(test)]
pub(crate) fn load_catalog(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
) -> Result<Option<Arc<agentic_analytics::SemanticCatalog>>, ConfigError> {
    use agentic_analytics::airlayer_compat::build_dialect_map;
    let resolved = react_context::resolved(config, ctx, base_dir)?;
    let dialects = build_dialect_map(&ctx.extra_connectors, &default_connector(ctx));
    react_context::catalog_of(&resolved.semantic_files, dialects)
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

/// What [`run_headless`] runs for: the agent, its context root, the eval's
/// notes, and whether a person can answer `ask_user` ([`HeadlessReact`]).
pub(crate) struct HeadlessRun<'a> {
    pub agent_ref: &'a str,
    pub base_dir: &'a Path,
    pub memory: &'a EvalMemory,
    pub can_ask: bool,
    /// The caller ran [`preflight`] on this context and it passed
    /// ([`HeadlessReact::falls_back`]), so the build skips it.
    pub preflighted: bool,
}

/// The headless branch: build the run, add the eval's `memory` (the only
/// place a headless run gets memory: Slack and the health probe pass none,
/// so they read and write no notes), then [`run_react_headless`].
pub(crate) async fn run_headless(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    mut ctx: BuildContext,
    run: HeadlessRun<'_>,
    prompt: String,
    destination: EventDestination,
) -> Result<String, HeadlessError> {
    let HeadlessRun {
        agent_ref,
        base_dir,
        memory,
        can_ask,
        preflighted,
    } = run;
    ctx.genai.agent_name = Some(agent_ref.to_string());
    let built = match preflighted {
        true => build_react_run_checked(platform, config, ctx, base_dir, can_ask).await,
        false => build_react_run_for(platform, config, ctx, base_dir, can_ask).await,
    };
    let mut run = built.map_err(HeadlessError::Run)?;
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

#[cfg(test)]
#[path = "react_trace_tests.rs"]
mod trace_tests;
