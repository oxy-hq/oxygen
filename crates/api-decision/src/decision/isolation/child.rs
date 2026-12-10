//! The child's half: `oxy decision-run` runs one decision run in its own process.
//!
//! Its [`ChildInput`] arrives on stdin, SIGTERM is the cancel, and the outcome is written
//! as JSON to the file the input names. Logs go to the inherited stdout and stderr, as the
//! worker's own do.

use agentic_core::delegation::TaskOutcome;
use tokio::signal::unix::{SignalKind, signal};
use tokio_util::sync::CancellationToken;

use super::ChildInput;
use crate::decision::executor::{DecisionRunExecutor, execute_run};
use crate::decision::payload::DecisionRunPayload;

/// Run the payload on stdin to its end and write its outcome. `Err` is a child that could
/// not run at all (no input, no outcome file); the supervisor then closes the run.
pub async fn run(executor: DecisionRunExecutor) -> Result<(), String> {
    first_to_go();
    // Before anything else: a SIGTERM that lands before the handler would kill the
    // child outright, and the run would end with no outcome instead of `cancelled`.
    let mut term = signal(SignalKind::terminate()).map_err(|e| format!("SIGTERM: {e}"))?;
    let input = ChildInput::from_stdin().await?;
    let payload: DecisionRunPayload = serde_json::from_value(input.payload)
        .map_err(|e| format!("bad decision run payload: {e}"))?;
    let mut deps = executor.deps(input.claim_epoch);
    deps.memory_budget = Some(input.budget_bytes);
    let cancel = CancellationToken::new();
    let run = execute_run(deps, payload, cancel.clone());
    tokio::pin!(run);
    // The cancel rides the run's own future, not a spawned task: SIGTERM cancels, and the
    // run winds down to its `cancelled` outcome as an in-process cancel does.
    let outcome: TaskOutcome = loop {
        tokio::select! {
            outcome = &mut run => break outcome,
            _ = term.recv(), if !cancel.is_cancelled() => {
                tracing::info!("decision run: asked to stop");
                cancel.cancel();
            }
        }
    };
    let json = serde_json::to_vec(&outcome).map_err(|e| format!("encoding the outcome: {e}"))?;
    std::fs::write(&input.outcome_file, json).map_err(|e| {
        let path = input.outcome_file.display();
        format!("writing the outcome to {path}: {e}")
    })
}

/// When the machine runs out of memory, the kernel kills this process before the worker:
/// a run may fail, the worker and its other tasks may not. Linux only; raising one's own
/// score needs no privilege.
fn first_to_go() {
    #[cfg(target_os = "linux")]
    if let Err(e) = std::fs::write("/proc/self/oom_score_adj", "1000") {
        tracing::warn!(error = %e, "decision run: could not raise its own OOM score");
    }
}
