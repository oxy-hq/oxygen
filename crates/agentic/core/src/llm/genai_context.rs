//! Who is asking, for an inference span: the data half of
//! `agentic_llm::genai`, moved here (domain R7) so a domain stamps it on a
//! client it builds through [`super::LlmClientFactory`] without naming the
//! LLM clients. The span code stays in `agentic_llm::genai`, which re-exports
//! these at their old paths.

use super::redact::TraceRedaction;

/// Who is asking, for per-tenant accounting and conversation correlation.
///
/// Every field is optional: the client is built in several places and not
/// all of them know the run. Set what is known with
/// [`super::LlmChat::with_genai_context`]; absent fields are simply not
/// recorded.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct GenAiContext {
    /// `gen_ai.conversation.id` — the thread / run the messages belong to.
    pub conversation_id: Option<String>,
    /// `gen_ai.agent.name` — the agent definition driving the call.
    pub agent_name: Option<String>,
    /// `oxy.org_id`, the tenant.
    pub org_id: Option<String>,
    /// `oxy.workspace_id`.
    pub workspace_id: Option<String>,
    /// `oxy.project_id`.
    pub project_id: Option<String>,
    /// What the spans must not record of the content (`redact`). Empty: all
    /// of it, as always.
    pub redact: TraceRedaction,
}
