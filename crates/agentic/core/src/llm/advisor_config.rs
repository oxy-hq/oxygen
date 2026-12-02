//! [`AdvisorConfig`], an Anthropic executor's advisor: the data, moved here
//! from `agentic_llm::advisor` (domain R7) so a domain puts it on a
//! [`super::ClientSpec`]. The wire code (the tool entry, the stream handling)
//! stays in `agentic-llm`, which re-exports this at its old path.

/// An advisor for an Anthropic executor.
#[derive(Debug, Clone, PartialEq)]
pub struct AdvisorConfig {
    /// The advisor model, at least as capable as the executor (the API
    /// returns 400 for a pair it does not accept).
    pub model: String,
    /// Advisor calls allowed per turn; past it the call returns
    /// `max_uses_exceeded` and the executor continues without advice.
    pub max_uses: Option<u32>,
    /// Cap on each call's output (thinking + text); 1024 at least.
    pub max_tokens: Option<u32>,
}
