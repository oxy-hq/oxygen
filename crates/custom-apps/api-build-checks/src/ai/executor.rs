//! Runs a queued notes task ([`super::task`]) on the worker fleet. Registered
//! for [`BUILD_CHECKS_AI_KIND`] by `oxy-server`'s `custom_apps_seams`.
//!
//! The work is [`super::run::run`]; this resolves the model it writes with
//! (the default model of the app's own workspace, [`super::model`]) and turns
//! what happened into the run's outcome:
//!
//! - `Done`: the notes were written, or there was nothing to write (the app
//!   or build is gone, the gate is off, an earlier run wrote them), or the
//!   workspace has no model and the two rows say so;
//! - `Failed`: the database could not be read or written, or the task
//!   panicked. A model call that fails is not a failed task: its note says so.
//!
//! Nothing retries the task, and nothing waits on it: a build's checks, its
//! state and its promote are the same with or without its notes.

use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::delegation::{TaskAssignment, TaskOutcome};
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use async_trait::async_trait;
use futures::FutureExt;
use oxy_custom_apps::promotion::ProductionDiffs;

use crate::ports::BuildChecksWorkspaces;
use sea_orm::DatabaseConnection;
use sentry::SentryFutureExt;
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::model::{self, NoteModel};
use super::run;
use super::task::{BUILD_CHECKS_AI_KIND, BuildChecksAiTask};

pub struct BuildChecksAiExecutor {
    pub db: DatabaseConnection,
    /// Opens the app's own workspace for its model, wired by `oxy-server`
    /// (domain S3-7).
    pub workspaces: Arc<dyn BuildChecksWorkspaces>,
    /// What the build changes against production, the summary's input: the
    /// promote saga's reader (`custom_apps_promote::production_diff`), handed
    /// in by `oxy-server` (domain CA3).
    pub diffs: Arc<dyn ProductionDiffs>,
}

#[async_trait]
impl TaskExecutor for BuildChecksAiExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let task = BuildChecksAiTask::from_spec(&assignment.spec)?;
        let (event_tx, event_rx) = mpsc::channel(1);
        let (outcome_tx, outcome_rx) = mpsc::channel(1);
        let db = self.db.clone();
        let workspaces = self.workspaces.clone();
        let diffs = self.diffs.clone();
        // The task reads what an app's pages show. A worker has no request
        // hub, so the custom-app tag is bound here: nothing captured while it
        // runs reaches Sentry as the platform's own.
        let hub = oxy_telemetry::sentry_filter::custom_app_hub();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        tokio::spawn(
            async move {
                // Notes dropped at a stop are the ones written so far, each a
                // row's own write: the same as a write that failed part way.
                // The notes are advisory, so no check's verdict waits on them.
                let writing =
                    run_with_workspace_model((&db, diffs.as_ref()), &task, workspaces.as_ref());
                let _ = outcome_tx.send(until_cancelled(&stop, writing).await).await;
                drop(event_tx);
            }
            .bind_hub(hub),
        );
        Ok(ExecutingTask {
            events: event_rx,
            outcomes: outcome_rx,
            cancel,
            answers: None,
        })
    }
}

/// [`run_guarded`] with the default model of the app's own workspace.
async fn run_with_workspace_model(
    (db, diffs): (&DatabaseConnection, &dyn ProductionDiffs),
    task: &BuildChecksAiTask,
    workspaces: &dyn BuildChecksWorkspaces,
) -> TaskOutcome {
    match model::of_workspace(db, task.workspace_id, workspaces).await {
        Ok(model) => run_guarded((db, diffs), task, Ok(&model)).await,
        Err(why) => run_guarded((db, diffs), task, Err(why)).await,
    }
}

/// The task's outcome; a panic ends in `Failed` like any other failure.
pub async fn run_guarded(
    (db, diffs): (&DatabaseConnection, &dyn ProductionDiffs),
    task: &BuildChecksAiTask,
    model: Result<&dyn NoteModel, String>,
) -> TaskOutcome {
    let ran = std::panic::AssertUnwindSafe(run::run((db, diffs), task, model))
        .catch_unwind()
        .await;
    let metadata = json!({ "app_id": task.app_id, "build_pk": task.build_pk,
        "attempt": task.attempt });
    let why = match ran {
        Ok(Ok(answer)) => {
            return TaskOutcome::Done {
                answer,
                metadata: Some(metadata),
            };
        }
        Ok(Err(why)) => why,
        Err(_) => "the task panicked".to_string(),
    };
    tracing::error!(app_id = %task.app_id, build_pk = %task.build_pk,
        "{BUILD_CHECKS_AI_KIND}: {why}");
    TaskOutcome::Failed(why)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use entity::{app_builds, apps};
    use oxy_custom_apps::promotion::ProductionDiff;
    use tokio::sync::Notify;
    use uuid::Uuid;

    use super::*;
    use crate::ports::OpenedWorkspace;

    /// How long a wait in a paused-clock test may last, in the test's own
    /// time.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(60);

    /// Sets its flag when the work holding it is dropped.
    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A workspace that never opens: `open` says it was reached, then waits
    /// for ever, as a workspace read that hangs does.
    struct NeverOpens {
        reached: Arc<Notify>,
        dropped: Arc<AtomicBool>,
    }

    #[async_trait]
    impl BuildChecksWorkspaces for NeverOpens {
        async fn open(&self, _: &DatabaseConnection, _: Uuid) -> Option<OpenedWorkspace> {
            let _dropped = Dropped(self.dropped.clone());
            self.reached.notify_one();
            std::future::pending().await
        }
    }

    struct NoDiffs;

    #[async_trait]
    impl ProductionDiffs for NoDiffs {
        async fn read(
            &self,
            _: &DatabaseConnection,
            _: &apps::Model,
            _: &app_builds::Model,
        ) -> ProductionDiff {
            unreachable!("the task never gets past opening its workspace")
        }
    }

    fn assignment() -> TaskAssignment {
        let task = BuildChecksAiTask {
            app_id: Uuid::from_u128(1),
            app_slug: "app".to_string(),
            org_id: Uuid::from_u128(2),
            workspace_id: Uuid::from_u128(3),
            build_pk: Uuid::from_u128(4),
            attempt: 1,
        };
        TaskAssignment {
            task_id: "t".to_string(),
            parent_task_id: None,
            run_id: "r".to_string(),
            spec: task.spec().expect("the task encodes"),
            policy: None,
            claim_epoch: agentic_core::NO_CLAIM,
        }
    }

    /// The token the executor hands back is the one its work watches: firing
    /// it ends a task that would never end by itself, as `Cancelled`, and the
    /// work is gone, not left running with nobody reading it. The clock is
    /// paused, so the bound on each wait is exact: it runs out only when
    /// nothing is left that could end the wait.
    #[tokio::test(start_paused = true)]
    async fn cancelling_the_task_stops_the_notes_and_reports_cancelled() {
        let reached = Arc::new(Notify::new());
        let dropped = Arc::new(AtomicBool::new(false));
        let executor = BuildChecksAiExecutor {
            // Never queried: the task hangs before its first read.
            db: DatabaseConnection::default(),
            workspaces: Arc::new(NeverOpens {
                reached: reached.clone(),
                dropped: dropped.clone(),
            }),
            diffs: Arc::new(NoDiffs),
        };
        let mut running = executor
            .execute(assignment())
            .await
            .expect("the task starts");

        // The work is running, and only a stop will end it.
        tokio::time::timeout(WAIT, reached.notified())
            .await
            .expect("the task never opened its workspace");
        assert!(!dropped.load(Ordering::SeqCst));
        running.cancel.cancel();

        let outcome = tokio::time::timeout(WAIT, running.outcomes.recv())
            .await
            .expect("the stop did not end the task");
        assert!(
            matches!(outcome, Some(TaskOutcome::Cancelled)),
            "{outcome:?}"
        );
        assert!(dropped.load(Ordering::SeqCst), "the work was not dropped");
    }
}
