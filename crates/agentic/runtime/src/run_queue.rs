//! [`DurableRunQueue`]: the runtime's implementation of the kernel
//! [`RunQueue`] port (domain R2), over `agentic_runs` and
//! `agentic_task_queue`.
//!
//! Stateless: the transaction comes with each call, so the composition root
//! builds it with no database handle and hands it to a domain as a required
//! value. Implemented for [`DatabaseTransaction`] only, so a caller cannot
//! write the run and its task on a bare connection, non-atomically.

use agentic_core::run_queue::{NewRootRun, RequeuedRoot, RunQueue, RunQueueError};
use sea_orm::DatabaseTransaction;

use crate::lifecycle::crud::insert_run;
use crate::orchestrator::crud::queue::{TaskScope, cancel_queued_tasks_for_run, enqueue_task};

/// Queues a domain's run on the durable queue, for the global-run driver.
#[derive(Debug, Clone, Copy, Default)]
pub struct DurableRunQueue;

#[async_trait::async_trait]
impl RunQueue<DatabaseTransaction> for DurableRunQueue {
    async fn submit_root(
        &self,
        tx: &DatabaseTransaction,
        run: NewRootRun,
    ) -> Result<(), RunQueueError> {
        let fail = |e: sea_orm::DbErr| RunQueueError {
            run_id: run.run_id.clone(),
            source: Box::new(e),
        };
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
        .map_err(fail)?;
        // A root task: its id is the run id, it has no parent, and no
        // in-process coordinator owns it.
        enqueue_task(
            tx,
            &run.run_id,
            &run.run_id,
            None,
            &run.spec,
            run.policy.as_ref(),
            TaskScope::Global,
        )
        .await
        .map_err(fail)
    }

    async fn resubmit_root(
        &self,
        tx: &DatabaseTransaction,
        root: RequeuedRoot,
    ) -> Result<(), RunQueueError> {
        // The same root task as `submit_root` writes; `enqueue_task` upserts
        // by task id, so the run's old task is replaced.
        enqueue_task(
            tx,
            &root.run_id,
            &root.run_id,
            None,
            &root.spec,
            root.policy.as_ref(),
            TaskScope::Global,
        )
        .await
        .map_err(|e| RunQueueError {
            run_id: root.run_id.clone(),
            source: Box::new(e),
        })
    }

    async fn cancel_queued(
        &self,
        tx: &DatabaseTransaction,
        run_id: &str,
    ) -> Result<u64, RunQueueError> {
        cancel_queued_tasks_for_run(tx, run_id)
            .await
            .map_err(|e| RunQueueError {
                run_id: run_id.to_string(),
                source: Box::new(e),
            })
    }
}
