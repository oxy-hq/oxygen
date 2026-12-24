//! The count of analytics runs that go to the FSM rather than react, with the
//! reason: one `fsm_fallback` event per run, so platform telemetry says who
//! would stop running if the FSM were deleted (Phase 5 step 5 of
//! `internal-docs/agent-engine-runtime.md`, "Counting FSM fallbacks").
//!
//! It is a `tracing` event, not an OTel counter. The question is per
//! workspace and per agent, and neither may be a Prometheus label (the label
//! budget in `internal-docs/platform-metrics.md`); this crate also takes no
//! platform crate (`oxy-telemetry`) in `src/`. A log line carries both, and
//! the platform log store counts it.
//!
//! Nothing here changes which runtime is picked: every function only reports
//! a decision already made. The fields are closed values, the agent's
//! workspace ref and ids.

use crate::platform::PlatformContext;

/// The event's target: filter on it, not on the message.
pub(crate) const TARGET: &str = "oxy::analytics::runtime_pick";

/// Where the run started. A closed set, written as the event's `entry`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A `PipelineBuilder` start a person can answer: a chat (queued or
    /// not), a custom-app ask.
    ServedStart,
    /// A queued agent task the coordinator drives (`TaskSpec::Agent`): an
    /// automation's agent step, a scheduled or backfill agent run. Its row
    /// exists before the start and no person can answer it.
    AgentTask,
    /// Slack (`run_agentic_streaming`).
    Slack,
    /// The Workspace Health agent probe (`run_agentic_eval`).
    Health,
}

impl Entry {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ServedStart => "served_start",
            Self::AgentTask => "agent_task",
            Self::Slack => "slack",
            Self::Health => "health",
        }
    }

    /// A served start's entry from what [`crate::react_served::decide`]
    /// reads: a row someone else inserted, for a run no person can answer, is
    /// a queued agent task. The executor's `execute_agent` is the only caller
    /// that sets both (`existing_run` and a no-clarification provider); a
    /// queued chat and a custom-app ask name an existing row with a person to
    /// ask, and an auto-accept chat inserts its own row.
    pub(crate) fn of_start(existing_run: bool, can_ask: bool) -> Self {
        match existing_run && !can_ask {
            true => Self::AgentTask,
            false => Self::ServedStart,
        }
    }
}

/// Which run fell back: its entry, the agent's workspace ref, and the run's
/// id where it has one (a headless run has none).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Site<'a> {
    pub entry: Entry,
    pub agent: &'a str,
    pub run_id: Option<&'a str>,
}

/// Emits the one `fsm_fallback` event for a run. Each pick site calls it
/// exactly once, on the branch that sends the run to the FSM.
pub(crate) fn emit(platform: &dyn PlatformContext, site: Site<'_>) {
    let workspace_id = platform.workspace_id();
    tracing::info!(
        target: TARGET,
        entry = site.entry.as_str(),
        reason = "flag_off",
        workspace_id = %workspace_id,
        agent = site.agent,
        run_id = site.run_id,
        "fsm_fallback"
    );
}

#[cfg(test)]
#[path = "fsm_fallback_tests.rs"]
pub(crate) mod tests;
