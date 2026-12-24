//! What a paused run stores: a run that calls `ask_user` parks, stores a
//! [`SuspendedRunData`] and resumes when the answer arrives.

/// What a run paused on a question stores, to be resumed with the answer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SuspendedRunData {
    /// What paused: `"react"` for an agent run, the step for an automation.
    /// Rows paused before the staged pipeline was removed carry its stage name
    /// (`"clarifying"`, `"solving"`, …) and cannot be resumed.
    pub from_state: String,
    /// The original user question that started this run.
    pub original_input: String,
    /// Trace ID for this run.
    pub trace_id: String,
    /// What the emitter needs to pick the run up again.
    pub stage_data: serde_json::Value,
    /// The question posed to the user.
    pub question: String,
    /// Optional suggested answers.
    pub suggestions: Vec<String>,
}
