//! [`LlmCallGate`]: the one port a model call passes on its way to a provider.
//!
//! Two questions, asked of one place: may this call run ([`LlmCallGate::admit`],
//! today a custom app's pause switch and the org kill switch), and what did it use
//! ([`LlmCallGate::record`]). A budget, a model policy or a rate limit is a
//! change behind this port, so it lands once for every caller.
//!
//! Who calls it: `agentic_llm::LlmClient`, around each provider request of a
//! client given a gate (`with_call_gate`), and the custom-app functions host
//! for `ctx.llm.complete`, which counts a call that never reached a provider
//! (no such model) as a failed one. A call is admitted and recorded by exactly
//! one of the two, never both.
//!
//! **Counts and names only.** Nothing here carries a prompt, an answer or a
//! provider's message, so an implementation has none to store.
//!
//! Design: `internal-docs/2026-12-11-document-intake-design.md` §5.7.

use async_trait::async_trait;
use uuid::Uuid;

use super::Usage;

/// Who is making a model call: the workspace whose model and key it spends,
/// and what in the product asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmCaller {
    pub workspace_id: Uuid,
    pub source: LlmCallSource,
}

/// What in the product asked for a model call. The variant decides where the
/// call's record lives, so a call is never counted in two places.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmCallSource {
    /// A custom app's function, through `ctx.llm.complete`.
    AppFunction {
        app_id: Uuid,
        function_name: String,
        environment: String,
    },
    /// A round of an agent run. Its record is the run's own `llm_end` events
    /// (`agentic_run_events`), which every cost reader already prices, so an
    /// implementation's `record` writes nothing for it.
    AgentRun,
    /// A platform surface that calls a model outside a run, by a fixed name
    /// (`world_model_proxy`).
    Surface(&'static str),
}

/// What one model call used. `failed` is a call that did not answer; it
/// carries no tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmCallUsage {
    pub model: String,
    pub failed: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

fn count(n: usize) -> u64 {
    u64::try_from(n).unwrap_or(u64::MAX)
}

impl LlmCallUsage {
    /// A call `model` answered, with the tokens the provider reported.
    pub fn answered(model: &str, usage: &Usage) -> Self {
        Self {
            model: model.to_string(),
            failed: false,
            input_tokens: count(usage.input_tokens),
            output_tokens: count(usage.output_tokens),
            cache_read_tokens: count(usage.cache_read_input_tokens),
            cache_write_tokens: count(usage.cache_creation_input_tokens),
        }
    }

    /// A call to `model` that did not answer.
    pub fn failed(model: &str) -> Self {
        Self {
            model: model.to_string(),
            failed: true,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
        }
    }
}

/// Why a call may not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlmRefusal {
    /// An admin paused the caller's model calls.
    Paused,
    /// An operator stopped model calls for the caller's whole org during an
    /// incident (the `pause_llm_calls` kill switch). Unlike [`Self::Paused`],
    /// it is not the caller's to undo.
    Suspended,
    /// The answer could not be read. A gate is a spend control, so it refuses
    /// rather than letting the call through. The reason is for a log, not for
    /// the caller's user.
    Unavailable(String),
}

impl std::fmt::Display for LlmRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LlmRefusal::Paused => write!(f, "model calls are paused for this caller"),
            LlmRefusal::Suspended => write!(
                f,
                "model calls are suspended for this organization by an operator; try again later"
            ),
            LlmRefusal::Unavailable(_) => write!(f, "model calls could not be checked just now"),
        }
    }
}

/// A usage record that was not written. The call it describes already ran, so
/// a caller logs this and carries on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LlmRecordError(pub String);

impl std::fmt::Display for LlmRecordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LlmRecordError {}

/// May this model call run, and what did it use. Neither method has a default:
/// one that admitted everything or recorded nothing would fail open.
#[async_trait]
pub trait LlmCallGate: Send + Sync {
    /// Asked before the provider request. Only `Ok` lets the call through.
    async fn admit(&self, caller: &LlmCaller) -> Result<(), LlmRefusal>;

    /// Told once per call, after it answered or failed.
    async fn record(&self, caller: &LlmCaller, usage: &LlmCallUsage) -> Result<(), LlmRecordError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_carries_the_providers_counts_and_a_failure_carries_none() {
        let usage = Usage {
            input_tokens: 11,
            output_tokens: 7,
            cache_read_input_tokens: 3,
            cache_creation_input_tokens: 2,
            ..Default::default()
        };
        let answered = LlmCallUsage::answered("m", &usage);
        assert_eq!((answered.model.as_str(), answered.failed), ("m", false));
        assert_eq!(
            (
                answered.input_tokens,
                answered.output_tokens,
                answered.cache_read_tokens,
                answered.cache_write_tokens
            ),
            (11, 7, 3, 2)
        );
        let failed = LlmCallUsage::failed("m");
        assert!(failed.failed);
        assert_eq!(
            failed.input_tokens
                + failed.output_tokens
                + failed.cache_read_tokens
                + failed.cache_write_tokens,
            0
        );
    }

    #[test]
    fn a_refusal_shows_no_reason_it_was_given() {
        let shown = LlmRefusal::Unavailable("connection to 10.0.0.4 refused".into()).to_string();
        assert!(!shown.contains("10.0.0.4"), "{shown}");
    }
}
