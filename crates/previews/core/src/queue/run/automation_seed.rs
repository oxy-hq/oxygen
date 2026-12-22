//! Seeding a workspace-preview procedure run: the one writer of a `preview:`
//! scoped root ref.
//!
//! The run is an ordinary automation run on the global queue — its row, its
//! `TaskSpec::Automation` — with one difference that does all the work: the
//! root `workflow_ref` is `preview:<run_id>:<ref>`. A pod that knows previews
//! drives the root with the preview platform (the host's `RunPlatformResolver`
//! finds the run in its registry) and strips the prefix for this run only. A
//! pod that does not resolves nothing under that name, and the run fails
//! instead of running as production.
//!
//! It lives beside its one caller, the preview queue ([`super::advance`]); it
//! moved here from `agentic_pipeline::automation_run`. The vocabulary it needs
//! (`preview_names`, the automation `SOURCE_TYPE` and the ref rule) is
//! agentic-core's, and the run row and its task are written through the kernel
//! `RunQueue` (domain R7), so `oxy-previews` depends on neither the facade, the
//! automation domain nor the runtime.

use agentic_core::automation_runs::{SOURCE_TYPE, check_workflow_ref};
use agentic_core::delegation::TaskSpec;
use agentic_core::preview_names;
use agentic_core::run_queue::{NewRootRun, RunQueue};
use sea_orm::DbErr;
use serde_json::{Value, json};
use uuid::Uuid;

/// Why a preview automation run could not be seeded. Displayed as the
/// runtime's `AutomationRunError` displayed the same two cases, which the
/// queue records as the start's failure.
#[derive(Debug, thiserror::Error)]
pub enum SeedError {
    /// The target is not a ref the public validator accepts.
    #[error("invalid request: {0}")]
    InvalidInput(String),
    #[error("database: {0}")]
    Db(#[from] DbErr),
}

/// Everything the seed needs. `run_id` is the host's registry id, which the
/// `agentic_runs` row shares.
pub struct PreviewAutomationSeed<'a> {
    pub run_id: &'a str,
    /// The unscoped, workspace-relative automation ref.
    pub target_ref: &'a str,
    pub variables: Option<Value>,
    pub workspace_id: Uuid,
    pub preview_key: &'a str,
    pub branch: &'a str,
}

/// Insert the run row and queue its root task on the global queue, through
/// `queue` in `tx` — pass the transaction that marked the host's registry row
/// running, so a row never exists without its task.
///
/// `metadata.workflow_ref` is the SCOPED ref on purpose: `retry_run` rebuilds a
/// retry from it, and a scoped ref is refused by the public validator, so a
/// preview run cannot be retried into a production run.
pub async fn seed_preview_automation_run<Tx: Sync>(
    tx: &Tx,
    queue: &dyn RunQueue<Tx>,
    seed: PreviewAutomationSeed<'_>,
) -> Result<(), SeedError> {
    check_workflow_ref(seed.target_ref).map_err(SeedError::InvalidInput)?;
    let scoped = preview_names::scoped(seed.run_id, seed.target_ref);
    let metadata = json!({
        "workflow_ref": scoped,
        "trigger": "preview",
        "preview_key": seed.preview_key,
        "branch": seed.branch,
        "cache_enabled": false,
        "variables": seed.variables,
    });
    let spec = TaskSpec::Automation {
        workflow_ref: scoped,
        variables: seed.variables,
        retry_from_run_id: None,
        cache_enabled: false,
        body: None,
        initial_render_context: None,
    };
    let run = NewRootRun {
        run_id: seed.run_id.to_string(),
        workspace_id: seed.workspace_id,
        name: format!("preview of {} on {}", seed.target_ref, seed.branch),
        source_type: SOURCE_TYPE.to_string(),
        metadata: Some(metadata),
        spec,
        policy: None,
    };
    queue
        .submit_root(tx, run)
        .await
        .map_err(|e| SeedError::Db(crate::queue::ports::queue_err(e)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::run_queue::{RequeuedRoot, RunQueueError};
    use agentic_core::task_queue::{DedupeKey, Enqueued};
    use std::sync::Mutex;

    /// A queue that records what it was asked to write, on a unit transaction.
    #[derive(Default)]
    struct Recording(Mutex<Vec<String>>);

    #[async_trait::async_trait]
    impl RunQueue<()> for Recording {
        async fn submit_root(&self, _: &(), run: NewRootRun) -> Result<(), RunQueueError> {
            self.0.lock().unwrap().push(run.run_id);
            Ok(())
        }
        async fn submit_root_once(
            &self,
            tx: &(),
            run: NewRootRun,
            _: &DedupeKey,
        ) -> Result<Enqueued, RunQueueError> {
            self.submit_root(tx, run).await?;
            Ok(Enqueued::Queued)
        }
        async fn resubmit_root(&self, _: &(), root: RequeuedRoot) -> Result<(), RunQueueError> {
            self.0.lock().unwrap().push(root.run_id);
            Ok(())
        }
        async fn cancel_queued(&self, _: &(), run_id: &str) -> Result<u64, RunQueueError> {
            self.0.lock().unwrap().push(run_id.to_string());
            Ok(0)
        }
    }

    fn seed(target_ref: &str) -> PreviewAutomationSeed<'_> {
        PreviewAutomationSeed {
            run_id: "r",
            target_ref,
            variables: None,
            workspace_id: Uuid::nil(),
            preview_key: "k",
            branch: "b",
        }
    }

    /// The seed refuses a target the public validator would, before writing
    /// anything: the queue is never asked.
    #[tokio::test]
    async fn the_seed_validates_the_unscoped_target() {
        let queue = Recording::default();
        for bad in [
            "",
            "../x.procedure.yml",
            "/abs.procedure.yml",
            "preview:r:x.yml",
        ] {
            let err = seed_preview_automation_run(&(), &queue, seed(bad))
                .await
                .expect_err(bad);
            assert!(matches!(err, SeedError::InvalidInput(_)), "{bad}: {err}");
            assert!(err.to_string().starts_with("invalid request: "), "{err}");
        }
        assert!(queue.0.lock().unwrap().is_empty());
    }

    /// A valid target queues one root run, under the run id.
    #[tokio::test]
    async fn a_valid_target_queues_the_run_under_its_id() {
        let queue = Recording::default();
        seed_preview_automation_run(&(), &queue, seed("x.procedure.yml"))
            .await
            .unwrap();
        assert_eq!(*queue.0.lock().unwrap(), vec!["r".to_string()]);
    }
}
