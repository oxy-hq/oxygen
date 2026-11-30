//! [`StartAutomationRequest`], the inputs to start an automation run, its
//! validation and its caps.
//!
//! Out of `agentic_pipeline::automation_run` (depth agentic-4, A2), which
//! re-exports them at their old path. Pure vocabulary: it names no domain
//! crate, so a caller that only seeds a run needs no pipeline.

use std::collections::HashMap;

use agentic_runtime::automation_run::{AutomationRunError, validate_automation_ref};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

/// Maximum entries allowed in [`StartAutomationRequest::invalidate_steps`].
///
/// Automations realistically have a few dozen steps; capping the list keeps a
/// malicious or malformed client from shipping (e.g.) 10k step names that
/// would be persisted into `agentic_runs.metadata` and re-read at seed time.
/// Picked generously so a legitimate automation can't trip it.
pub const MAX_INVALIDATE_STEPS: usize = 256;

/// Maximum total entries across all steps in [`StartAutomationRequest::invalidate_iterations`].
///
/// Automation authors might fan out a few dozen iterations per loop; a
/// well-formed "retry these failed iterations" call almost always has
/// fewer than 100 total entries. The cap is generous enough to never
/// trip a legitimate caller and tight enough that a malformed payload
/// can't bloat `agentic_workflow_state.invalidate_iterations`.
pub const MAX_INVALIDATE_ITERATION_ENTRIES: usize = 1024;

/// Inputs for `agentic_pipeline::automation_run::start_automation_run`.
#[derive(Debug, Clone, Deserialize)]
pub struct StartAutomationRequest {
    /// Path to a `.automation.yml` / `.procedure.yml`,
    /// relative to the workspace root.
    pub workflow_ref: String,
    /// Optional variables for the automation's render context.
    #[serde(default)]
    pub variables: Option<Value>,
    /// Prior run id whose successful step results may be reused.
    #[serde(default)]
    pub retry_from_run_id: Option<String>,
    /// Opt-in cache flag; only consulted when `retry_from_run_id` is set.
    #[serde(default)]
    pub cache_enabled: bool,
    /// Step names to force-invalidate on this retry — even if the prior
    /// run's hash for them matches, the decider treats them as cache
    /// misses and re-executes. The cascade naturally invalidates
    /// downstream steps because their `render_context` depends on the
    /// re-run step's fresh result.
    ///
    /// Persisted on the new run's `agentic_runs.metadata` so the
    /// executor's per-decision `prior_state` filter can read it on every
    /// decision pass without a dedicated column.
    #[serde(default)]
    pub invalidate_steps: Option<Vec<String>>,
    /// Per-step iteration indices to force-replay on this retry, ignoring
    /// the per-iteration cache. Map of step name → indices.
    ///
    /// Composes with `cache_enabled` + `retry_from_run_id`: the decider's
    /// loop branch checks this map and skips cache-reuse for any
    /// `(step_name, index)` pair listed here, even if the prior status
    /// was `"done"`. Used by the UI's "Retry with overrides" flow when
    /// an admin wants to re-run specific iterations whose outputs they
    /// know to be stale.
    ///
    /// Persisted at seed onto the new run's
    /// `agentic_workflow_state.invalidate_iterations` column so the
    /// decider reads inline (no per-decision metadata round-trip).
    #[serde(default)]
    pub invalidate_iterations: Option<HashMap<String, Vec<usize>>>,
    /// Thread to associate this run with. When set, the run row is linked
    /// via `agentic_runs.thread_id`, which lets the chat-thread automation
    /// page recover state on reload — without the link, an in-memory-only
    /// zustand log buffer is the sole source of truth and the page goes
    /// blank after a refresh.
    #[serde(default)]
    pub thread_id: Option<String>,
    /// Soft FK → `agentic_schedules.id`. Internal-only — only the scheduler
    /// fire path sets this; HTTP/CLI input cannot, so callers can't spoof
    /// which schedule a run "came from".
    #[serde(skip_deserializing, default)]
    pub schedule_id: Option<String>,
    /// How this run was triggered: `"scheduled"`, `"manual"`, `"backfill"`.
    /// Internal-only — see `schedule_id` for the same reasoning. Stamped
    /// onto `agentic_runs.metadata.trigger` so the dashboard can show
    /// where a run came from.
    #[serde(skip_deserializing, default)]
    pub trigger: Option<String>,
    /// The cron-scheduled time this run is replaying (UTC). Set by the
    /// backfill path so downstream date-aware logic can use the
    /// *intended* fire time rather than `now()`. Stamped onto
    /// `agentic_runs.metadata.logical_date`.
    #[serde(skip_deserializing, default)]
    pub logical_date: Option<chrono::DateTime<chrono::Utc>>,
    /// Run id this run is a retry of. Set by `retry_run`; stamped onto
    /// `agentic_runs.metadata.retry_of` so the UI can link a retry back
    /// to the run that triggered it.
    #[serde(skip_deserializing, default)]
    pub retry_of: Option<String>,
}

impl StartAutomationRequest {
    /// Validate the client-supplied fields up-front, before any DB writes.
    ///
    /// Run by `start_automation_run` on entry. Returning
    /// [`AutomationRunError::InvalidInput`] surfaces a clear 400 to the HTTP
    /// caller instead of a downstream YAML-parse failure (or worse, a
    /// path-traversal read attempt that's only blocked deeper in the stack).
    pub fn validate(&self) -> Result<(), AutomationRunError> {
        validate_automation_ref(&self.workflow_ref)?;
        if let Some(ref steps) = self.invalidate_steps
            && steps.len() > MAX_INVALIDATE_STEPS
        {
            return Err(AutomationRunError::InvalidInput(format!(
                "invalidate_steps has {} entries; max is {MAX_INVALIDATE_STEPS}",
                steps.len()
            )));
        }
        // Cap `invalidate_iterations` by total entry count across all
        // steps so a malformed payload can't ship (e.g.) 10k indices
        // per step. Unknown step names aren't rejected here — the
        // automation body isn't parsed yet; the decider silently no-ops
        // entries that don't match a step, matching `invalidate_steps`.
        if let Some(ref map) = self.invalidate_iterations {
            let total: usize = map.values().map(|v| v.len()).sum();
            if total > MAX_INVALIDATE_ITERATION_ENTRIES {
                return Err(AutomationRunError::InvalidInput(format!(
                    "invalidate_iterations has {total} total entries; max is \
                     {MAX_INVALIDATE_ITERATION_ENTRIES}"
                )));
            }
        }
        // Parse strictly so a typo'd thread_id surfaces here as a 400
        // rather than silently producing an unlinked run that the chat-thread
        // reload path can't recover.
        if let Some(ref tid) = self.thread_id
            && Uuid::parse_str(tid).is_err()
        {
            return Err(AutomationRunError::InvalidInput(format!(
                "thread_id {tid:?} is not a valid UUID"
            )));
        }
        Ok(())
    }
}
