//! Headless entry points: run an analytics agent outside an HTTP request and
//! hand back the answer text — the eval runner, Slack, the Workspace Health
//! agent probe, and the document librarian.
//!
//! No run row, no SSE stream: the caller owns what happens to the answer.
//!
//! Every entry point takes an agent **ref**, never a path on this node's disk,
//! and reads it through [`agent_definition::read_analytics_agent`], the reader
//! an Ask run uses. On a host with a compile boundary that is the revision's
//! row and nothing else, so a headless run works on a pod with no files.

use std::path::Path;
use std::sync::Arc;

use agentic_analytics::AnalyticsEvent;
use agentic_analytics::config::{AgentConfig, BuildContext};
use agentic_core::events::Event;

use crate::agent_definition::{self, AgentDefinitionError};
use crate::context_documents;
use crate::platform::{self, PlatformContext};
use crate::react_mode::RunMode;
use crate::react_run;
pub use crate::react_run::memory::EvalMemory;
pub use memory_merge::merge_eval_notes;

/// The runs of Slack and the Workspace Health probe: no person can answer one,
/// so it states the reading it chose instead of asking.
const NOBODY_TO_ASK: RunMode = RunMode {
    can_ask: false,
    sql_only: false,
};
/// The eval harness's runs (`oxy test`, the eval route): `ask_user` stays,
/// because the harness grades a run that asked ([`CLARIFYING_QUESTION_PREFIX`]).
const HARNESS: RunMode = RunMode {
    can_ask: true,
    sql_only: false,
};

/// What to do with each `Event<AnalyticsEvent>` a headless run emits. `Drain`
/// discards them; `Forward` hands every row that maps to an event, core
/// `done` / `error` included, to a caller-owned sink and never blocks the run.
pub(crate) enum EventDestination {
    Drain,
    Forward(tokio::sync::mpsc::Sender<Event<AnalyticsEvent>>),
}

/// The headless run's errors and its clarifying-question prefix:
/// `agentic-runtime`'s (by way of `agentic-ports`, depth agentic-4) (A2), re-exported here at their old
/// path.
pub use agentic_runtime::errors::{CLARIFYING_QUESTION_PREFIX, HeadlessError};

/// Run an agentic analytics agent headlessly and return its answer text.
///
/// `agent_ref` is a workspace ref (`_analytics.agentic.yml`,
/// `agents/foo.agentic.yml`, or a bare stem), resolved like an Ask run's agent:
/// the host's compile boundary answers, and only a host with none (the CLI,
/// tests) reads its working copy. The Workspace Health agent probe calls this
/// from fleet pods that have no files to read.
///
/// It gets no `ask_user` and no memory. The verdict reads only this result:
/// `Ok` passes, and a failed run is [`HeadlessError::Run`].
pub async fn run_agentic_eval(
    platform: Arc<dyn PlatformContext>,
    agent_ref: &str,
    prompt: String,
) -> Result<String, HeadlessError> {
    let destination = EventDestination::Drain;
    run_agentic_headless(
        platform,
        agent_ref,
        prompt,
        destination,
        (NOBODY_TO_ASK, None),
    )
    .await
}

/// Run ONE turn against an agent's instructions — no tools, no databases.
///
/// # Why this exists beside [`run_agentic_eval`]
///
/// `run_agentic_eval` drives a warehouse agent: it is refused before it reads a
/// word of the prompt if it has no database (`react_refusal`). That is correct
/// for an agent whose job is to write SQL, and it makes the same entry point
/// unusable for an agent whose job is to read what it was handed.
///
/// The document librarian behind `POST /api/documents/ask` is the first of
/// those. Its material arrives in the prompt, already filtered by the asker's
/// own read permissions, and giving it a warehouse connector to satisfy the
/// builder would hand a documents question the ability to run a query — the
/// opposite of what that route's design turns on.
///
/// So this is the narrow door: resolve the model the agent's `llm:` block
/// names, take `instructions:` as the system prompt, send one message, return
/// the text. Everything an analytics run adds — tools, retrieval, subruns — is
/// absent by construction rather than by configuration.
///
/// The agent is named by a workspace ref and read the way every other run
/// reads one ([`agent_definition::read_analytics_agent`]): from the compiled
/// revision on a host that has one, so a caller of this is not tied to a pod
/// holding a working copy.
pub async fn run_agentic_answer(
    platform: Arc<dyn PlatformContext>,
    agent_ref: &str,
    prompt: String,
) -> Result<String, String> {
    /// A ceiling for an agent that names none. An answer over four documents
    /// is a few sentences; a run that produces more than this has misunderstood
    /// the job, and paying for it silently is how a per-question cost becomes a
    /// per-month surprise.
    const DEFAULT_MAX_TOKENS: u32 = 2048;

    let config = {
        let ctx_root = platform.context_root().await;
        agent_definition::read_analytics_agent(&*platform, agent_ref, ctx_root.path())
            .await
            .map_err(|e| format!("failed to load agentic config {agent_ref}: {e}"))?
    };

    let info = platform
        .resolve_model(config.llm.model_ref.as_deref(), config.llm.model.is_some())
        .await
        .ok_or_else(|| {
            format!(
                "no model configured for agent {agent_ref} — its `llm:` names {:?}, \
                 which does not resolve in this project's config.yml",
                config.llm.model_ref
            )
        })?;

    // Behind the platform's call gate, as every run's client (G3).
    let client = crate::run_llm::client(
        &*platform,
        &agentic_core::llm::ClientSpec::from_model_info(&info),
    );
    // An agent with no `instructions:` gets an empty system prompt rather than
    // a default one. A librarian's whole behaviour is in that block, and
    // substituting house instructions for a missing one would answer in a
    // voice nobody wrote.
    let system = config.instructions.as_deref().unwrap_or("");
    client
        .complete_with_max_tokens(
            system,
            &prompt,
            config.llm.max_tokens.unwrap_or(DEFAULT_MAX_TOKENS),
        )
        .await
        .map_err(|e| format!("agent {agent_ref} failed to answer: {e}"))
}

/// Variant of [`run_agentic_eval`] that forwards each
/// `Event<AnalyticsEvent>` to `event_sink` as it arrives, in addition to
/// returning the final answer text.
///
/// Used by surfaces that want to render intermediate events (Slack SQL
/// artifact capture, chart uploads, etc.) instead of only the final text.
/// Forwarding uses `try_send` so a closed / full caller sink never stalls
/// the run — events are dropped (with a warn log) on full, which is the
/// right tradeoff for unfanout-able surfaces like Slack where chart render
/// latency can dwarf typical event burst rates.
///
/// `agent_ref` is read like [`run_agentic_eval`]'s: Slack passes the path its
/// picker or a saved preference holds, and on a fleet pod that resolves
/// against the compiled revision, never a file.
///
/// The run gets no `ask_user` and no memory. Its rows arrive as events:
/// `query_executed`, `result_chart`, `result_table`, `answer_result`.
pub async fn run_agentic_streaming(
    platform: Arc<dyn PlatformContext>,
    agent_ref: &str,
    prompt: String,
    event_sink: tokio::sync::mpsc::Sender<Event<AnalyticsEvent>>,
) -> Result<String, String> {
    run_agentic_headless(
        platform,
        agent_ref,
        prompt,
        EventDestination::Forward(event_sink),
        (NOBODY_TO_ASK, None),
    )
    .await
    .map_err(|e| e.to_string())
}

/// [`run_agentic_streaming`] for the eval harness: the run may ask a question,
/// which the harness grades, and it has notes. An agent's `runtime:` key is
/// ignored. The first event is `RuntimeSelected`.
/// `memory` is the eval's notes ([`EvalMemory`]): the run reads and
/// writes them.
pub async fn run_agentic_streaming_with_states(
    platform: Arc<dyn PlatformContext>,
    agent_ref: &str,
    prompt: String,
    event_sink: tokio::sync::mpsc::Sender<Event<AnalyticsEvent>>,
    memory: &EvalMemory,
) -> Result<String, String> {
    run_agentic_headless(
        platform,
        agent_ref,
        prompt,
        EventDestination::Forward(event_sink),
        (HARNESS, Some(memory)),
    )
    .await
    .map_err(|e| e.to_string())
}

/// Shared body of [`run_agentic_eval`] and the streaming variants.
/// Loads the agent, resolves connectors and runs react.
async fn run_agentic_headless(
    platform: Arc<dyn PlatformContext>,
    agent_ref: &str,
    prompt: String,
    destination: EventDestination,
    (mode, memory): (RunMode, Option<&EvalMemory>),
) -> Result<String, HeadlessError> {
    let ctx_root = platform.context_root().await;
    // See `start_analytics`: keep `ctx_root` alive across context resolution.
    let base_dir = ctx_root.path().to_path_buf();

    let (config, domain_docs) = load_agent(&*platform, agent_ref, &base_dir).await?;
    if agentic_analytics::is_brief_agent(&config) {
        return crate::brief_run::run_headless(&platform, config, agent_ref, prompt).await;
    }
    let ctx = build_context(&*platform, &config, domain_docs, &base_dir).await;
    let memory = memory.cloned().unwrap_or_default();
    let run = react_run::HeadlessRun {
        agent_ref,
        base_dir: base_dir.as_path(),
        memory: &memory,
        mode,
    };
    react_run::run_headless(&*platform, &config, ctx, run, prompt, destination).await
}

/// The agent's definition and the context documents it names.
///
/// A ref is read by [`agent_definition::read_analytics_agent`], the reader an
/// Ask run's loader uses, so a headless run and a chat run of the same agent
/// read the same definition from the same place. A definition that does not
/// parse is [`HeadlessError::Invalid`]; every other failure here is
/// [`HeadlessError::Load`]. Both are flattened to strings like the rest of this
/// module: its callers hand them to a person (an eval, a health probe, a Slack
/// reply) and have no retry to give "retryable" to.
async fn load_agent(
    platform: &dyn PlatformContext,
    agent_ref: &str,
    base_dir: &Path,
) -> Result<(AgentConfig, Option<Vec<String>>), HeadlessError> {
    let read = agent_definition::read_analytics_agent(platform, agent_ref, base_dir).await;
    let config = read.map_err(|e| match e {
        e @ (AgentDefinitionError::Missing(_)
        | AgentDefinitionError::Unavailable(_)
        | AgentDefinitionError::OutsideWorkspace(_)) => {
            HeadlessError::Load(format!("failed to load agentic config {agent_ref}: {e}"))
        }
        AgentDefinitionError::Invalid(e) => {
            HeadlessError::Invalid(format!("agentic config {agent_ref} is not valid: {e}"))
        }
    })?;
    let docs = context_documents::resolve(platform, &config)
        .await
        .map_err(|e| {
            HeadlessError::Load(format!("failed to read the agent's context documents: {e}"))
        })?;
    Ok((config, docs))
}

/// The run's context: model, timezone, and the connectors for the agent's
/// databases plus any its `context:` references. It gets the platform's
/// read-only connector where it has one, as a served chat does
/// ([`platform::react_connectors`]); without it, an `airhouse_managed`
/// database has only the role connection, which react refuses.
async fn build_context(
    platform: &dyn PlatformContext,
    config: &AgentConfig,
    domain_docs: Option<Vec<String>>,
    base_dir: &Path,
) -> BuildContext {
    let mut ctx = BuildContext {
        domain_docs,
        ..BuildContext::default()
    };
    ctx.project_model_info = platform
        .resolve_model(config.llm.model_ref.as_deref(), config.llm.model.is_some())
        .await;
    ctx.timezone = platform.timezone();
    // The platform's rollups, as a served chat forwards them (`start_analytics`),
    // so an eval can be answered from a pre-aggregation.
    ctx.preagg = crate::rollup_reads::rollups(platform.preagg_context());

    // Read once for the checks and the build; no revision, so nothing read here
    // outlives the run.
    let (effective_databases, connectors, context) =
        platform::react_connectors(platform, config, base_dir, None).await;
    context.onto(&mut ctx);
    ctx.extra_default_connector = effective_databases
        .iter()
        .find(|name| connectors.contains_key(*name))
        .cloned();
    ctx.extra_connectors = connectors;
    ctx
}

#[cfg(test)]
#[path = "headless_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "headless_run_tests.rs"]
mod run_tests;

#[path = "react_memory_merge.rs"]
pub(crate) mod memory_merge;
