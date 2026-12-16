//! The memory merge for served chats, queued on the worker fleet.
//!
//! A served run's reflection turn may add notes, and the prompt lists at most
//! [`agentic_runtime::react::notes_section`]'s caps, oldest dropped first. So
//! after a served run that could write notes ends `Done`, [`MergeTrigger`]
//! re-reads the owner's notes and, when they no longer fit, queues one
//! `react_memory_merge` task for that owner, unless one is already queued or
//! claimed (the queue's dedupe key decides). A missed trigger heals on the
//! next run that writes.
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
use agentic_core::task_queue::{DedupeKey, Enqueued, NewTask, TaskQueue};
use agentic_runtime::lifecycle::crud::runs::insert_run;
use agentic_runtime::react::{
    DbMemoryStore, MemoryStore, MergeError, NoteOwner, fits, latest, merge_notes,
};
use sea_orm::{DatabaseConnection, TransactionTrait};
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
///
/// The queue decides, on the merge's dedupe key ([`merge_key`]): a live merge
/// for the owner holds it, so a second enqueue joins that one and its run row
/// is rolled back with it. A claimed merge counts: a second would ask the
/// model again for notes the first already merges. Concurrent triggers on any
/// replica queue one merge (it was a read-then-write before the key, gap G10).
pub async fn enqueue_memory_merge(
    db: &DatabaseConnection,
    request: &MemoryMergeRequest,
) -> Result<Option<String>, String> {
    let run_id = Uuid::new_v4().to_string();
    let spec = TaskSpec::Custom {
        kind: MEMORY_MERGE_KIND.into(),
        payload: serde_json::to_value(request).map_err(|e| e.to_string())?,
    };
    let key = merge_key(&spec, request.owner());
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
    let task = NewTask {
        task_id: &run_id,
        run_id: &run_id,
        parent_task_id: None,
        spec: &spec,
        policy: None,
        scope: TaskScope::Global,
        available_at: None,
    };
    let queued = crate::drivers::TASK_QUEUE
        .enqueue_once(&txn, task, &key)
        .await
        .map_err(crate::drivers::queue_db_err)
        .map_err(|e| e.to_string())?;
    if let Enqueued::Joined { .. } = queued {
        txn.rollback().await.map_err(|e| e.to_string())?;
        return Ok(None);
    }
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(Some(run_id))
}

/// One live merge per owner: the workspace, then the user whose notes merge.
pub(crate) fn merge_key(spec: &TaskSpec, owner: NoteOwner) -> DedupeKey {
    DedupeKey::for_spec(
        spec,
        &[&owner.workspace_id.to_string(), &owner.user_id.to_string()],
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> TaskSpec {
        TaskSpec::Custom {
            kind: MEMORY_MERGE_KIND.into(),
            payload: serde_json::Value::Null,
        }
    }

    /// The stored key, pinned: it is what a live merge on another replica
    /// (perhaps an older build) is matched on, so a change splits the two.
    #[test]
    fn the_merge_key_is_the_kind_then_the_workspace_then_the_user() {
        let owner = NoteOwner {
            workspace_id: Uuid::from_u128(1),
            user_id: Uuid::from_u128(2),
        };
        assert_eq!(
            merge_key(&spec(), owner).as_str(),
            "custom/react_memory_merge:00000000-0000-0000-0000-000000000001:\
             00000000-0000-0000-0000-000000000002"
        );
        assert!(merge_key(&spec(), owner).belongs_to(&spec()));
    }

    /// Two owners in one workspace, or one user in two, merge independently.
    #[test]
    fn each_owner_has_a_key_of_its_own() {
        let a = NoteOwner {
            workspace_id: Uuid::from_u128(1),
            user_id: Uuid::from_u128(2),
        };
        let other_user = NoteOwner {
            user_id: Uuid::from_u128(3),
            ..a
        };
        let other_workspace = NoteOwner {
            workspace_id: Uuid::from_u128(4),
            ..a
        };
        assert_ne!(merge_key(&spec(), a), merge_key(&spec(), other_user));
        assert_ne!(merge_key(&spec(), a), merge_key(&spec(), other_workspace));
    }
}
