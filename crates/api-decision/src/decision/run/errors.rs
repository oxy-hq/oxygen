//! What a failed run stores in `decision_runs.error`, which the poll and list routes return to
//! every caller who may see the run, a narrowed one included (DE-25). A failure inside the
//! platform, a warehouse's own error ([`super::super::inputs::params::read_failed`]) and the
//! entity an input refused are logged, not stored; refusals written for the author (a bad
//! spec, a missing build, a module's own error) are stored as they are.

use oxy_decision::DecisionError;
use uuid::Uuid;

use super::Closing;

/// A failure inside the platform (a database write, a process): what failed, stored; why,
/// logged under the run's id.
pub(crate) fn internal(run_id: Uuid, what: &str, cause: impl std::fmt::Display) -> Closing {
    tracing::error!(%run_id, error = %cause, "decision run: {what} failed");
    Closing::Failed(format!(
        "{what} failed on an internal error; the server log has the cause, under this run's id"
    ))
}

/// An engine error as the run stores it: an input refusal names its input, not the entity it
/// refused, which a caller narrowed away from that entity must not learn.
pub(crate) fn stored(e: &DecisionError) -> String {
    match e {
        DecisionError::Input(i) if !i.entity.is_empty() => {
            tracing::warn!(input = %i.input, entity = %i.entity, why = %i.why, "decision run: an input refused an entity");
            // Only a quoted mention, as the platform's reasons write one: a bare key can be a
            // number (`21`) or short token that also appears as other text (reviews F3, F4).
            // The platform's own reasons no longer name the key at all.
            let why = (i.why).replace(&format!("`{}`", i.entity), "`<entity>`");
            format!("input `{}` for one of the run's entities: {why}", i.input)
        }
        // A checkpoint write the database refused: its text was logged by the hook, under
        // the run's id (`hooks::DbHooks::save`).
        DecisionError::Hook(_) => "saving a finished batch failed on an internal error; the \
                                   server log has the cause, under this run's id"
            .to_string(),
        e => e.to_string(),
    }
}
