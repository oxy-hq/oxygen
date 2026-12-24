//! What a react run does with the `.agentic.yml` keys the FSM reads: the keys
//! it cannot honor are listed as ignored (and logged) before any connector or
//! model work, and the data-freshness hint it can honor is computed here.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use agentic_analytics::SemanticCatalog;
use agentic_analytics::compute_freshness_hint;
use agentic_analytics::config::{
    AgentConfig, AgentRuntime, BuildContext, LlmConfigYaml, StateConfig,
};
use agentic_connector::DatabaseConnector;
use agentic_core::llm::LlmVendor;
use agentic_llm::engine::EngineConfig;

/// An `.agentic.yml` key a react run does not honor: the run goes on without
/// it, and the key is named in a warning and on the served run's metadata
/// ([`ignored_patch`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IgnoredKey {
    /// The key, as written in the YAML (`states.solving.instructions`).
    pub key: String,
    /// Why react cannot honor it.
    pub reason: String,
}

impl IgnoredKey {
    fn new(key: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            reason: reason.into(),
        }
    }
}

/// The keys this agent sets that a react run ignores. An agent that sets
/// them is still served on react, without their effect: the analytics FSM is
/// being removed (`internal-docs/agent-engine-runtime.md`, Phase 5), and no
/// key here stops an answer. Keys come in a fixed order (state names sorted,
/// then the automation files) so the list reads the same every time. Every
/// other key is honored; the full list, key by key, is in
/// `internal-docs/agent-engine-runtime.md` ("Config keys under react").
pub(crate) fn ignored_keys(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
    preview: bool,
) -> Vec<IgnoredKey> {
    let mut found = unsupported_agent_keys(config, ctx);
    let mut states: Vec<&String> = config.states.keys().collect();
    states.sort_unstable();
    for name in states {
        found.extend(unsupported_state_keys(name, &config.states[name]));
    }
    found.extend(ignored_automations(config, ctx, base_dir, preview));
    found
}

/// Logs `ignored` once for the run of `agent`: the agent and each key with
/// its reason, never the question or the prompt. Nothing when it is empty.
pub(crate) fn warn_ignored(agent: &str, ignored: &[IgnoredKey]) {
    if ignored.is_empty() {
        return;
    }
    let keys: Vec<&str> = ignored.iter().map(|k| k.key.as_str()).collect();
    let reasons: Vec<String> = ignored
        .iter()
        .map(|k| format!("{}: {}", k.key, k.reason))
        .collect();
    tracing::warn!(
        agent,
        ignored_keys = ?keys,
        reasons = %reasons.join("; "),
        "runtime: react ignores config keys it cannot honor; the agent runs without them"
    );
}

/// The run metadata patch that records `ignored` on a served run
/// (`{"ignored_keys": [{"key", "reason"}]}`), or `None` when it is empty.
pub(crate) fn ignored_patch(ignored: &[IgnoredKey]) -> Option<serde_json::Value> {
    if ignored.is_empty() {
        return None;
    }
    let keys: Vec<serde_json::Value> = ignored
        .iter()
        .map(|k| serde_json::json!({ "key": k.key, "reason": k.reason }))
        .collect();
    Some(serde_json::json!({ IGNORED_KEYS: keys }))
}

/// The run metadata key [`ignored_patch`] writes.
pub(crate) const IGNORED_KEYS: &str = "ignored_keys";

/// The automation files this agent's `context:` reaches, the FSM's
/// "automations as answers": its `search_automations` stage can answer by
/// running one, and react has no such stage, so the agent stops answering
/// that way. React's file tools never list them (`react::files`). The list
/// is the FSM's own, by name ([`AgentConfig::context_automation_yamls`]: the
/// YAML part of `resolve_context`'s `automation_files`, reading no file), so
/// the two runtimes cannot disagree about which files count; its verified
/// `.sql` files are left out, because react runs those (`react::verified`).
///
/// Not listed, as the FSM has no automation runner either:
/// - in a workspace `preview` (`platform::preview::is_preview`, which
///   includes a custom app's staging ask, where the org's flag can pick
///   react): the FSM's runner is withheld there
///   (`platform::preview::automation_subrun_runner`);
/// - a `context:` glob that does not parse: the FSM's served path then
///   builds no runner (`resolve_context(..).ok()`), and the react build
///   reports the bad pattern itself when it reads the files.
fn ignored_automations(
    config: &AgentConfig,
    ctx: &BuildContext,
    base_dir: &Path,
    preview: bool,
) -> Option<IgnoredKey> {
    if preview {
        return None;
    }
    // The same list either way: a context the caller resolved holds every
    // automation YAML the globs reach (`ResolvedContext::automation_yamls`).
    let found = match &ctx.resolved_context {
        Some(resolved) => resolved.automation_yamls(),
        None => config.context_automation_yamls(base_dir).ok()?,
    };
    let files: Vec<String> = found
        .iter()
        .map(|path| {
            let shown = path.strip_prefix(base_dir).unwrap_or(path);
            shown.display().to_string()
        })
        .collect();
    let first = files.first()?;
    let more = match files.len() {
        1 => String::new(),
        n => format!(" and {} more", n - 1),
    };
    Some(IgnoredKey::new(
        "context (automations)",
        format!("react cannot run an automation as an answer; it leaves out {first}{more}"),
    ))
}

/// Whether the agent's solving model is on the Anthropic provider, the only
/// one that applies `llm.max_tokens` and runs `llm.advisor`. The ignored
/// list and the build read this one function, so they cannot disagree.
pub(crate) fn on_anthropic(config: &AgentConfig, ctx: &BuildContext) -> bool {
    matches!(config.solving_model_info(ctx).vendor, LlmVendor::Anthropic)
}

/// The top-level and `llm:` keys react ignores. Both structs are
/// destructured whole, so a new key has to be placed: honored (bound to
/// `_`, with where react reads it) or ignored (pushed).
fn unsupported_agent_keys(config: &AgentConfig, ctx: &BuildContext) -> Vec<IgnoredKey> {
    let AgentConfig {
        instructions: _,  // the system prompt (ReactInputs.instructions)
        timezone: _,      // the date hint (effective_timezone)
        databases: _,     // the connectors the host resolves
        context: _,       // search/read files and the catalog; automations: ignored_automations
        states: _,        // per state, in unsupported_state_keys
        llm,              // below
        thinking: _,      // solving_thinking
        validation,       // ignored: react runs no validation rules
        semantic_engine,  // ignored: react routes only through airlayer
        runtime,          // `fsm` is ignored: there is no choice of runtime
        semantic_only: _, // the query tool and prompt (ReactInputs.semantic_only)
    } = config;
    let LlmConfigYaml {
        model_ref: _,         // solving_model_info
        vendor: _,            // solving_model_info
        model: _,             // solving_model_info
        api_key: _,           // solving_model_info
        base_url: _,          // solving_model_info
        max_tokens,           // honored on Anthropic only (engine_config)
        thinking: _,          // solving_thinking
        extended_thinking: _, // the served toggle (extended_thinking_overrides)
        advisor,              // react_client_spec and the prompt; Anthropic only
    } = llm;
    let mut found = Vec::new();
    if *runtime == Some(AgentRuntime::Fsm) {
        found.push(IgnoredKey::new(
            "runtime",
            "agents no longer choose a runtime; remove the key",
        ));
    }
    if semantic_engine.is_some() {
        found.push(IgnoredKey::new(
            "semantic_engine",
            "react queries only the airlayer views in the agent's context, not a vendor engine",
        ));
    }
    if validation.is_some() {
        found.push(IgnoredKey::new(
            "validation",
            "react runs no validation rules",
        ));
    }
    // Only the Anthropic provider applies an output cap; `engine_config`
    // passes none to the others.
    let anthropic = on_anthropic(config, ctx);
    if max_tokens.is_some() && !anthropic {
        found.push(IgnoredKey::new(
            "llm.max_tokens",
            "only the Anthropic provider applies an output cap",
        ));
    }
    // The advisor is Anthropic's server tool; no other provider runs it, so
    // the build neither declares it nor tells the model about it.
    if advisor.is_some() && !anthropic {
        found.push(IgnoredKey::new(
            "llm.advisor",
            "the advisor is an Anthropic server tool",
        ));
    }
    found
}

/// The keys of `states.<name>` react ignores. The react loop is one model
/// client, the FSM's `solving` one, so only `solving`'s `model` and
/// `thinking` reach it; `instructions` and `max_retries` reach it on no
/// state (its prompt is the top-level `instructions`, its loop has its own
/// budgets). Destructured whole, so a new state key has to be placed here.
fn unsupported_state_keys(name: &str, state: &StateConfig) -> Vec<IgnoredKey> {
    let StateConfig {
        instructions,
        thinking,
        max_retries,
        model,
    } = state;
    let solving = name == "solving";
    let single_client = "react runs the solving state's model client alone";
    let set = [
        (
            "instructions",
            instructions.is_some(),
            "react's prompt takes the top-level instructions only",
        ),
        ("thinking", thinking.is_some() && !solving, single_client),
        (
            "max_retries",
            max_retries.is_some(),
            "react's loop has its own turn and cost budgets",
        ),
        ("model", model.is_some() && !solving, single_client),
    ];
    set.into_iter()
        .filter(|(_, ignored, _)| *ignored)
        .map(|(key, _, reason)| IgnoredKey::new(format!("states.{name}.{key}"), reason))
        .collect()
}

/// The engine's settings: the solving state's thinking, the dynamic hint and
/// `llm.max_tokens` on a provider that applies it ([`on_anthropic`]; on the
/// others it is an ignored key).
pub(crate) fn engine_config(
    config: &AgentConfig,
    ctx: &BuildContext,
    system_date_hint: String,
) -> EngineConfig {
    EngineConfig {
        thinking: config.solving_thinking(ctx),
        system_date_hint: Some(system_date_hint),
        max_tokens: config.llm.max_tokens.filter(|_| on_anthropic(config, ctx)),
        ..EngineConfig::default()
    }
}

/// The connector `query` uses when it is given no `database`: the agent's
/// `extra_default_connector`, else the first name in order (the FSM's rule).
pub(crate) fn default_connector(ctx: &BuildContext) -> String {
    ctx.extra_default_connector
        .clone()
        .or_else(|| ctx.extra_connectors.keys().min().cloned())
        .unwrap_or_default()
}

/// The dynamic system suffix: the date hint, and the data-coverage line
/// beside it when the catalog declares freshness views, as the FSM's
/// `system_hint` does. Kept out of the cached prefix.
pub(crate) async fn dynamic_hint(
    date: String,
    workspace_key: &str,
    catalog: Option<&SemanticCatalog>,
    connectors: &HashMap<String, Arc<dyn DatabaseConnector>>,
    default: &str,
) -> String {
    let Some(catalog) = catalog else { return date };
    match compute_freshness_hint(workspace_key, catalog, connectors, default).await {
        Some(freshness) => format!("{date}\n{freshness}"),
        None => date,
    }
}

#[cfg(test)]
#[path = "react_config_tests.rs"]
pub(crate) mod tests;
