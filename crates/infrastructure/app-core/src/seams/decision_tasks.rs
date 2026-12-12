//! The decision surface's seams: its task kind and `ctx.math`'s runs installed process-wide.

use std::sync::{Arc, OnceLock};

/// The decision surface's task kind (`oxy-api-decision`), which runs a decision module and
/// so needs [`super::TaskDeps::decision_host`]: without one the kind is not registered, a
/// queued run fails as unknown on this node and the retry policy lands it on one that has
/// a host. The string, not the surface's constant: `oxy-surface-core` cannot name that crate.
pub const DECISION_RUN_TASK_KIND: &str = "decision_run";

static DECISION_RUNS: OnceLock<Arc<dyn crate::function_seam::DecisionRuns>> = OnceLock::new();
/// Install `ctx.math`'s decision runs for this process. First install wins, as for
/// [`install_global_ticks`]; `None` installs nothing.
pub fn install_decision_runs(runs: Option<Arc<dyn crate::function_seam::DecisionRuns>>) {
    if let Some(runs) = runs {
        let _ = DECISION_RUNS.set(runs);
    }
}
/// The installed decision runs; `None` until [`install_decision_runs`] ran with one.
pub fn decision_runs() -> Option<&'static Arc<dyn crate::function_seam::DecisionRuns>> {
    DECISION_RUNS.get()
}
