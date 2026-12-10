//! The memory merge for served chats, queued on the worker fleet.
//!
//! A served run's reflection turn may add notes, and the prompt lists at most
//! [`agentic_runtime::react::notes_section`]'s caps, oldest dropped first. So
//! after a served run that could write notes ends `Done`, [`MergeTrigger`]
//! re-reads the owner's notes and, when they no longer fit, queues one
//! `react_memory_merge` task for that owner, unless one is already queued or
//! claimed. A missed trigger heals on the next run that writes.
//!
//! The task ([`run_memory_merge`]) runs as the user who owns the notes: the
//! host rebuilds the triggering run's requester context, and the merge asks
//! that run's agent model. The model is asked with no lock held; the apply
//! checks that no run changed the old notes meanwhile
//! (`DbMemoryStore::apply_merge`), so concurrent chats are safe.
//!
//! The payload and the run row hold ids and counts only, never note text.

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::TaskSpec;
use agentic_core::task_queue::{NewTask, TaskQueue};
use agentic_runtime::lifecycle::crud::runs::insert_run;
use agentic_runtime::react::{
    DbMemoryStore, MemoryStore, MergeError, NoteOwner, fits, latest, merge_notes,
};
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, FromQueryResult, Statement,
    TransactionTrait,
};
use uuid::Uuid;

use crate::platform::PlatformContext;

// The kind, the request and the outcome: `agentic-runtime`'s (by way of `agentic-ports`) since depth
// agentic-4 (B1). The request and the outcome stay re-exported at their old
// paths, which this crate's integration tests name.
use agentic_runtime::queued_run::memory_merge::MEMORY_MERGE_KIND;
pub use agentic_runtime::queued_run::memory_merge::{MemoryMergeRequest, MergeOutcome};

/// Set on a served run that may write notes ([`crate::react_served`]).
#[derive(Clone)]
pub struct MergeTrigger {
    pub db: DatabaseConnection,
    pub owner: NoteOwner,
    pub agent_id: String,
}

impl MergeTrigger {
    /// After the run `run_id` ended `Done`: queues a merge when the owner's
    /// notes overflow the prompt. Never fails the run; a failure is logged.
    pub async fn after_done(&self, run_id: &str) {
        let store = DbMemoryStore::new(self.db.clone(), self.owner, None);
        let overflows = match store.facts().await {
            Ok(facts) => !fits(&latest(facts)),
            Err(e) => {
                return tracing::warn!(run_id, error = %e, "react memory: notes unreadable; no merge queued");
            }
        };
        if !overflows {
            return;
        }
        let request = MemoryMergeRequest {
            workspace_id: self.owner.workspace_id,
            user_id: self.owner.user_id,
            agent_id: self.agent_id.clone(),
            source_run_id: run_id.to_string(),
        };
        match enqueue_memory_merge(&self.db, &request).await {
            Ok(Some(merge_run)) => tracing::info!(run_id, merge_run, "react memory: merge queued"),
            Ok(None) => {}
            Err(e) => tracing::warn!(run_id, error = %e, "react memory: merge not queued"),
        }
    }
}

/// Queues a merge for `request`'s owner and returns its run id, or `None`
/// when one is already queued or claimed for that owner.
pub async fn enqueue_memory_merge(
    db: &DatabaseConnection,
    request: &MemoryMergeRequest,
) -> Result<Option<String>, String> {
    if merge_is_pending(db, request.owner()).await? {
        return Ok(None);
    }
    let run_id = Uuid::new_v4().to_string();
    let spec = TaskSpec::Custom {
        kind: MEMORY_MERGE_KIND.into(),
        payload: serde_json::to_value(request).map_err(|e| e.to_string())?,
    };
    // The run row and its queue row commit together: a run committed alone
    // is "never started" to a booting server's cleanup, which fails it.
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    let question = "Merge memory notes";
    insert_run(
        &txn,
        &run_id,
        question,
        None,
        MEMORY_MERGE_KIND,
        None,
        request.workspace_id,
    )
    .await
    .map_err(|e| e.to_string())?;
    crate::drivers::TASK_QUEUE
        .enqueue(
            &txn,
            NewTask {
                task_id: &run_id,
                run_id: &run_id,
                parent_task_id: None,
                spec: &spec,
                policy: None,
                scope: TaskScope::Global,
                available_at: None,
            },
        )
        .await
        .map_err(crate::drivers::queue_db_err)
        .map_err(|e| e.to_string())?;
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(run_id))
}

/// Whether a merge for `owner` is queued or claimed. A claimed one counts:
/// a second would ask the model again for notes the first already merges.
async fn merge_is_pending(db: &impl ConnectionTrait, owner: NoteOwner) -> Result<bool, String> {
    #[derive(FromQueryResult)]
    struct Pending {
        pending: i64,
    }
    let row = Pending::find_by_statement(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT count(*)::int8 AS pending FROM agentic_task_queue \
         WHERE queue_status IN ('queued', 'claimed') \
           AND spec->>'kind' = $1 \
           AND spec->'payload'->>'workspace_id' = $2 \
           AND spec->'payload'->>'user_id' = $3",
        [
            MEMORY_MERGE_KIND.into(),
            owner.workspace_id.to_string().into(),
            owner.user_id.to_string().into(),
        ],
    ))
    .one(db)
    .await
    .map_err(|e| e.to_string())?;
    Ok(row.is_some_and(|r| r.pending > 0))
}

/// Merges `request`'s owner's notes with `request.agent_id`'s model, on
/// `platform` (the triggering run's requester context).
pub async fn run_memory_merge(
    platform: &dyn PlatformContext,
    db: &DatabaseConnection,
    request: &MemoryMergeRequest,
) -> Result<MergeOutcome, String> {
    if !platform.react_memory_enabled().await {
        return Ok(MergeOutcome::Off);
    }
    let engine = crate::headless::memory_merge::memory_engine(platform, &request.agent_id).await?;
    merge_with(&*engine, db, request).await
}

/// [`run_memory_merge`]'s merge, with `engine` given.
pub async fn merge_with(
    engine: &dyn agentic_core::react::Engine,
    db: &DatabaseConnection,
    request: &MemoryMergeRequest,
) -> Result<MergeOutcome, String> {
    let store = DbMemoryStore::new(db.clone(), request.owner(), None);
    let run_id = format!("merge-{}", request.source_run_id);
    match merge_notes(engine, &store, &run_id).await {
        Ok(Some(report)) => Ok(MergeOutcome::Merged(report)),
        Ok(None) => Ok(MergeOutcome::Fit),
        Err(MergeError::Changed) => Ok(MergeOutcome::Changed),
        Err(e) => Err(e.to_string()),
    }
}
