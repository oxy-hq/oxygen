//! The pipeline's half of a queued analytics attempt: [`attempt`] with the
//! analytics execution stamp passed in, and [`beside_the_pipeline`], which
//! hands a started pipeline to the worker.
//!
//! The sequence itself — admission, the stamp, the heartbeat, the [`Settled`]
//! report — is `agentic_runtime::queued_run`'s since depth agentic-4 (B0); see
//! its docs for the rule it enforces (a run's pipeline starts at most once).

use std::future::Future;
use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::hub_task::spawn_with_hub;
use agentic_runtime::entity::run;
use agentic_runtime::queued_run::{Settled, heartbeat};
use sea_orm::DatabaseConnection;

use super::AnalyticsExecutionStamp;

/// One claimed attempt, start to report: `agentic_runtime::queued_run::attempt`
/// on the analytics domain's execution stamp ([`AnalyticsExecutionStamp`]).
/// The signature every executor already calls.
pub async fn attempt<P, Prep, PrepFut, Start, StartFut>(
    db: &DatabaseConnection,
    run_id: &str,
    prepare: Prep,
    start: Start,
) -> ExecutingTask
where
    Prep: FnOnce(run::Model) -> PrepFut,
    PrepFut: Future<Output = Result<P, Settled>>,
    Start: FnOnce(P, heartbeat::Beating) -> StartFut,
    StartFut: Future<Output = ExecutingTask>,
{
    agentic_runtime::queued_run::attempt(
        db,
        Arc::new(AnalyticsExecutionStamp),
        run_id,
        prepare,
        start,
    )
    .await
}

/// Hand a started pipeline's task to the worker, and stop `beating` when the
/// pipeline stops — at a terminal outcome or at a suspension.
///
/// The watcher carries the claiming task's hub (`agentic_core::hub_task`), as
/// every spawn inside the agentic crates does.
pub fn beside_the_pipeline(
    started: crate::StartedPipeline,
    beating: heartbeat::Beating,
) -> ExecutingTask {
    let (task, pipeline_stopped) = started.into_executing_task();
    spawn_with_hub(async move {
        let _ = pipeline_stopped.await;
        beating.stop().await;
    });
    task
}

#[cfg(test)]
mod tests;
