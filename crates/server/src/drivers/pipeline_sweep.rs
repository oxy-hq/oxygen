//! The app pipelines' stall sweeper (`internal-docs/2026-12-24-airconductor-pipelines-design.md`
//! §11.10, phase 2d), run by the periodic tick's global step.
//!
//! The decisions are `agentic_runtime::pipeline_control_store`'s
//! (`stalled_runs`, `sweep_one`). This root adds what only it can read: the
//! pipeline's source function and resources from the build the environment
//! serves (`resolve_pipeline`). A build that no longer runs the pipeline
//! fails the run; a lookup that fails leaves it for the next tick.
//!
//! Several nodes may sweep at once: `sweep_one` locks the run row, and a
//! re-queued page joins the one another node queued under the same key.
//!
//! It also ends reset and rewind requests whose task was lost
//! (`end_lost_controls`), so a dead-lettered request does not refuse every
//! later one.

use agentic_runtime::pipeline_control_store::{
    SWEEP_BATCH, SweepSource, Swept, end_lost_controls, stalled_runs, sweep_one,
};
use oxy_api_custom_apps_functions::pipeline_source::{ResolveError, resolve_pipeline};
use sea_orm::DatabaseConnection;

/// Sweep once. Returns how many stalled runs and lost requests it settled.
pub(crate) async fn sweep(db: &DatabaseConnection) -> usize {
    let queue = crate::runtime_host::task_queue();
    let lost = match end_lost_controls(db, queue.as_ref(), SWEEP_BATCH).await {
        Ok(ids) => ids.len(),
        Err(e) => {
            tracing::warn!(target: "pipelines", error = %e, "stall sweep: lost requests failed");
            0
        }
    };
    lost + sweep_runs(db, queue.as_ref()).await
}

async fn sweep_runs(
    db: &DatabaseConnection,
    queue: &dyn agentic_core::task_queue::TaskQueue<sea_orm::DatabaseTransaction>,
) -> usize {
    let stalled = match stalled_runs(db, queue, SWEEP_BATCH).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "pipelines", error = %e, "stall sweep: reading runs failed");
            return 0;
        }
    };
    let mut settled = 0;
    for s in stalled {
        let run = &s.run;
        let resolved = match resolve_pipeline(db, run.app_id, &run.environment, &run.pipeline).await
        {
            Ok(r) => Some(r),
            Err(ResolveError::Gone(_)) => None,
            Err(ResolveError::Transient(why)) => {
                tracing::warn!(target: "pipelines", run_id = %run.id, "stall sweep: {why}");
                continue;
            }
        };
        let order: Vec<String> = resolved
            .as_ref()
            .map(|r| r.spec.resources.keys().cloned().collect())
            .unwrap_or_default();
        let source = resolved.as_ref().map(|r| SweepSource {
            source_function: &r.source_function,
            order: &order,
        });
        match sweep_one(db, queue, &s, source).await {
            Ok(Swept::Gone) => {}
            Ok(swept) => {
                settled += 1;
                tracing::info!(
                    target: "pipelines",
                    run_id = %run.id,
                    pipeline = %run.pipeline,
                    ?swept,
                    "stall sweep settled a run"
                );
            }
            Err(e) => {
                tracing::warn!(target: "pipelines", run_id = %run.id, error = %e, "stall sweep failed");
            }
        }
    }
    settled
}
