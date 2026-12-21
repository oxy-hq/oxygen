//! `MemoryMergeExecutor`: runs `react_memory_merge` tasks
//! (`agentic_runtime::queued_run::memory_merge`) on the worker fleet.
//!
//! One executor per process, holding a `db` handle and the analytics driver
//! port the merge runs through (`AnalyticsRuns::memory_merge`, depth
//! agentic-4 B3), like the health-eval executor; `oxy-server`'s
//! `drivers::driver_tasks` registers it. Each task rebuilds the context its triggering run
//! was requested in ([`RequesterContexts::platform`]), so the merge reads the agent and
//! its model key as that user, and the note owner is that user.
//!
//! Up from `oxy-workspace-runtime`'s `memory_merge_executor` in depth E6
//! (4/5), beside the chat run's executor ([`crate::chat_run`]).

use agentic_core::delegation::{TaskAssignment, TaskOutcome, TaskSpec};
use std::sync::Arc;

use agentic_core::airconductor::ExecutingTask;
use agentic_core::task_executor::{TaskExecutor, until_cancelled};
use agentic_runtime::drivers::AnalyticsRuns;
use agentic_runtime::queued_run::memory_merge::{
    MEMORY_MERGE_KIND, MemoryMergeRequest, MergeOutcome,
};
use async_trait::async_trait;
use sea_orm::DatabaseConnection;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::ports::RequesterContexts;

/// How long a merge waits before its context is tried again (the workspace
/// is not compiled on this node yet, or a lookup failed), and for how long in
/// all before it is dead-lettered.
const RETRY_SECS: u64 = 60;
const MAX_WAIT_SECS: u64 = 30 * 60;

pub struct MemoryMergeExecutor {
    pub db: DatabaseConnection,
    /// What the requester's context is built through (domain S3-3;
    /// `oxy-server`'s adapter over the workspace runtime).
    pub requesters: Arc<dyn RequesterContexts>,
    /// The analytics driver port the merge runs through (depth agentic-4, B3).
    pub analytics: Arc<dyn AnalyticsRuns>,
}

#[async_trait]
impl TaskExecutor for MemoryMergeExecutor {
    async fn execute(&self, assignment: TaskAssignment) -> Result<ExecutingTask, String> {
        let request = request_of(&assignment.spec)?;
        let (_event_tx, events) = mpsc::channel(1);
        let (outcome_tx, outcomes) = mpsc::channel(1);
        let db = self.db.clone();
        let requesters = self.requesters.clone();
        let analytics = self.analytics.clone();
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        agentic_core::hub_task::spawn_with_hub(async move {
            // A merge dropped at a stop is one that failed there: the model
            // is asked with no lock held, and a write cut part way leaves
            // duplicates the next merge folds, never a loss.
            let merging = merge(&db, requesters.as_ref(), analytics.as_ref(), &request);
            let outcome = until_cancelled(&stop, merging).await;
            if outcome_tx.send(outcome).await.is_err() {
                tracing::warn!("react memory merge: outcome dropped");
            }
        });
        Ok(ExecutingTask {
            events,
            outcomes,
            cancel,
            answers: None,
        })
    }
}

fn request_of(spec: &TaskSpec) -> Result<MemoryMergeRequest, String> {
    let TaskSpec::Custom { kind, payload } = spec else {
        return Err(format!("unexpected spec for MemoryMergeExecutor: {spec:?}"));
    };
    if kind != MEMORY_MERGE_KIND {
        return Err(format!("unknown memory merge kind: {kind}"));
    }
    serde_json::from_value(payload.clone()).map_err(|e| format!("bad {kind} payload: {e}"))
}

/// Runs the merge as the triggering run's requester. A run or requester that
/// is gone ends the task with nothing done: there is no one to merge as.
async fn merge(
    db: &DatabaseConnection,
    requesters: &dyn RequesterContexts,
    analytics: &dyn AnalyticsRuns,
    request: &MemoryMergeRequest,
) -> TaskOutcome {
    let done = |answer: serde_json::Value| TaskOutcome::Done {
        answer: answer.to_string(),
        metadata: None,
    };
    let skipped = |reason: &str| done(serde_json::json!({ "merged": false, "reason": reason }));
    let run = match agentic_runtime::crud::get_run(db, &request.source_run_id).await {
        Ok(Some(run)) => run,
        Ok(None) => return skipped("source run gone"),
        Err(e) => return retry(format!("source run lookup failed: {e}")),
    };
    let platform = match requesters.platform(db, &run).await {
        Ok(Some(platform)) => platform,
        Ok(None) => return skipped("no requester"),
        Err(e) if e.is_transient() => return retry(e.to_string()),
        Err(e) => return TaskOutcome::Failed(format!("requester context: {e}")),
    };
    match analytics.memory_merge(platform.as_ref(), request).await {
        Ok(outcome) => {
            if let MergeOutcome::Merged(r) = &outcome {
                tracing::info!(before = r.before, after = r.after, "react memory merged");
            }
            done(outcome.summary())
        }
        Err(e) => TaskOutcome::Failed(e),
    }
}

fn retry(reason: String) -> TaskOutcome {
    TaskOutcome::Deferred {
        delay_secs: RETRY_SECS,
        max_wait_secs: MAX_WAIT_SECS,
        reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_memory_merge_spec_with_a_good_payload_is_taken() {
        let good = serde_json::json!({
            "workspace_id": uuid::Uuid::nil(), "user_id": uuid::Uuid::nil(),
            "agent_id": "agents/a.agentic.yml", "source_run_id": "r1",
        });
        let spec = |kind: &str, payload| TaskSpec::Custom {
            kind: kind.into(),
            payload,
        };
        assert_eq!(
            request_of(&spec(MEMORY_MERGE_KIND, good.clone()))
                .unwrap()
                .source_run_id,
            "r1"
        );
        assert!(request_of(&spec("preagg_cycle", good)).is_err());
        assert!(request_of(&spec(MEMORY_MERGE_KIND, serde_json::json!({}))).is_err());
    }
}
