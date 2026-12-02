//! Agent probe: ask an agentic agent a fixed question and assert it answers.
//!
//! This is the widest probe and the only one that spends tokens — it exercises
//! the LLM key, the agent runtime, tool dispatch, and SQL generation in one shot.
//! Any non-error answer passes; the probe does not judge correctness, only that
//! the round-trip completes.
//!
//! The runtime follows the org's `react_runtime` flag, as a served chat does.
//! Off, the run is the FSM: a suspended run (the agent asked a clarifying
//! question) surfaces as an error string from the pipeline, which is the right
//! outcome there: a smoke prompt that can't be answered outright is a broken
//! probe. On, the run is react with no `ask_user`: it answers the most likely
//! reading and states it, so it never suspends; an agent react cannot serve
//! runs on the FSM. The probe reads no memory and writes no notes either way.
//! The verdict reads only the result, so both runtimes give the same signal.
//!
//! The agent is named by its workspace ref and read the way Ask reads it: from
//! the compiled revision, falling back to the working copy only on a node that
//! has one. Health evals run on serve and worker pods, which hold no checkout,
//! so resolving the ref to a file here failed every probe on the fleet.

use std::sync::Arc;

use agentic_runtime::drivers::{HeadlessMode, HeadlessRequest};
use agentic_runtime::errors::HeadlessError;
use agentic_runtime::platform::PlatformContext;

use super::ProbeFailure;
use oxy_workspace_runtime::project_ctx::OxyProjectContext;

pub(crate) async fn ask(
    analytics: &super::super::Analytics,
    ctx: &Arc<OxyProjectContext>,
    agent_ref: &str,
    prompt: &str,
) -> Result<(), ProbeFailure> {
    let platform: Arc<dyn PlatformContext> = ctx.clone();
    let request = HeadlessRequest {
        platform,
        agent_ref: agent_ref.to_string(),
        prompt: prompt.to_string(),
        mode: HeadlessMode::Eval,
    };
    (analytics.headless(request).await)
        .map(|_| ())
        .map_err(|e| failure(agent_ref, e))
}

/// An agent that could not be read is a probe we could not run (Degraded). An
/// agent whose definition does not parse, or that loaded and then failed — no
/// LLM key, a bad query — is broken (Unhealthy).
fn failure(agent_ref: &str, e: HeadlessError) -> ProbeFailure {
    match e {
        HeadlessError::Load(e) => {
            ProbeFailure::Unavailable(format!("agent '{agent_ref}' could not be loaded: {e}"))
        }
        HeadlessError::Invalid(e) => {
            ProbeFailure::Broken(format!("agent '{agent_ref}' is invalid: {e}"))
        }
        HeadlessError::Run(e) => ProbeFailure::Broken(format!("agent '{agent_ref}' failed: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The probe's verdict follows the pipeline's split: only an agent it
    /// could not find is Unavailable; one that does not parse is Broken, as it
    /// was when the probe read the file itself.
    #[test]
    fn an_invalid_definition_is_broken_and_a_missing_one_unavailable() {
        let r = "_analytics.agentic.yml";
        assert!(matches!(
            failure(r, HeadlessError::Invalid("YAML parse error".into())),
            ProbeFailure::Broken(_)
        ));
        assert!(matches!(
            failure(r, HeadlessError::Load("not found".into())),
            ProbeFailure::Unavailable(_)
        ));
        assert!(matches!(
            failure(r, HeadlessError::Run("no model".into())),
            ProbeFailure::Broken(_)
        ));
    }
}
