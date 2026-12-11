//! [`DurableRunQueue`]: the runtime's implementation of the kernel
//! [`RunQueue`] port (domain R2), over `agentic_runs` and the kernel
//! [`TaskQueue`] port.
//!
//! The transaction comes with each call. The run row is the runtime's own; the
//! root task goes through the `TaskQueue` the composition hands in (AC1 prep),
//! so this names none of the queue's code. Implemented for
//! [`DatabaseTransaction`] only, so a caller cannot write the run and its task
//! on a bare connection, non-atomically.

use std::sync::Arc;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::{TaskPolicy, TaskSpec};
use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue, RunQueueError};
use agentic_core::task_queue::{NewTask, QueueError, TaskQueue};
use sea_orm::DatabaseTransaction;

use crate::lifecycle::crud::insert_run;

/// Queues a domain's run on the durable queue, for the global-run driver.
#[derive(Clone)]
pub struct DurableRunQueue {
    queue: Arc<dyn TaskQueue<DatabaseTransaction>>,
}

impl DurableRunQueue {
    /// `queue` takes the run's root task.
    pub fn new(queue: Arc<dyn TaskQueue<DatabaseTransaction>>) -> Self {
        Self { queue }
    }
}

impl std::fmt::Debug for DurableRunQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DurableRunQueue").finish_non_exhaustive()
    }
}

/// A root task: its id is the run id, it has no parent, no in-process
/// coordinator owns it, and it is claimable now.
fn root_task<'a>(
    run_id: &'a str,
    spec: &'a TaskSpec,
    policy: Option<&'a TaskPolicy>,
) -> NewTask<'a> {
    NewTask {
        task_id: run_id,
        run_id,
        parent_task_id: None,
        spec,
        policy,
        scope: TaskScope::Global,
        available_at: None,
    }
}

/// The queue's own error as the run's: its source is the adapter's error (a
/// `sea_orm::DbErr`), moved across unwrapped, so the text and a caller's
/// downcast are what the direct crud call gave.
fn queue_fail(run_id: &str) -> impl FnOnce(QueueError) -> RunQueueError + '_ {
    move |e| RunQueueError {
        run_id: run_id.to_string(),
        source: e.source,
    }
}

#[async_trait::async_trait]
impl RunQueue<DatabaseTransaction> for DurableRunQueue {
    async fn submit_root(
        &self,
        tx: &DatabaseTransaction,
        run: NewRootRun,
    ) -> Result<(), RunQueueError> {
        // The run row first: the queue row references it.
        insert_run(
            tx,
            &run.run_id,
            &run.name,
            None,
            &run.source_type,
            run.metadata.clone(),
            run.workspace_id,
        )
        .await
        .map_err(|e| RunQueueError {
            run_id: run.run_id.clone(),
            source: Box::new(e),
        })?;
        let task = root_task(&run.run_id, &run.spec, run.policy.as_ref());
        self.queue
            .enqueue(tx, task)
            .await
            .map_err(queue_fail(&run.run_id))
    }

    async fn resubmit_root(
        &self,
        tx: &DatabaseTransaction,
        root: RequeuedRoot,
    ) -> Result<(), RunQueueError> {
        // The same root task as `submit_root` writes; the enqueue upserts by
        // task id, so the run's old task is replaced.
        let task = root_task(&root.run_id, &root.spec, root.policy.as_ref());
        self.queue
            .enqueue(tx, task)
            .await
            .map_err(queue_fail(&root.run_id))
    }

    async fn cancel_queued(
        &self,
        tx: &DatabaseTransaction,
        run_id: &str,
    ) -> Result<u64, RunQueueError> {
        self.queue
            .cancel_for_run(tx, run_id)
            .await
            .map_err(queue_fail(run_id))
    }
}
