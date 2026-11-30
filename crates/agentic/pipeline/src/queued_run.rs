//! An analytics run whose pipeline a driver starts from the queue, not the
//! request that asked for it.
//!
//! The request does two things and starts nothing:
//!
//! 1. [`check_analytics_agent`] answers the questions a client should hear on
//!    the start itself — the agent does not exist (`404`), or the workspace is
//!    not compiled yet (`503`, retryable) — by the same reads
//!    `PipelineBuilder::start` makes before it inserts a run.
//! 2. [`seed_queued_analytics_run`] writes the run, its extension row and its
//!    `queued` Global entry in one transaction. Without the transaction a
//!    failure between them leaves a `running` run that nothing will ever
//!    drive. The queue's wake-up is a NOTIFY held until commit, so no driver
//!    is woken for a row it cannot see yet.
//!
//! The driver that claims the entry starts the pipeline with
//! `PipelineBuilder::existing_run`, so it inserts nothing: the row this seed
//! wrote is the run.
//!
//! **The submitter must not `register` the run in its `RuntimeState`.** A
//! process holding a notifier for a run it does not drive parks its chat
//! stream on a notifier nothing rings (`agentic-http` `routes/run.rs`,
//! `timer_is_the_wake_source`). Every process but the driver keeps no
//! notifier, so its streams poll; the driver registers one and wakes
//! instantly.
//!
//! What every driver of such a run shares — the claim-safe [`attempt`], its
//! [`admission`] rule, the [`heartbeat`] beside the pipeline and the
//! [`Settled`] report of an attempt that does not start one — is the
//! `sequence` module (out of `oxy-workspace-runtime`'s `queued_analytics` in
//! depth E6): the run's pipeline starts at most once.
//!
//! Since depth agentic-4 (B0) that sequence, and the queued chat's
//! vocabulary, are `agentic_ports::queued_run`'s, re-exported here at their
//! old paths. The stamp the sequence takes a run with is the analytics
//! domain's, so ports takes it as the `ExecutionStamp` port and
//! [`AnalyticsExecutionStamp`] is its implementation. [`attempt`] here is
//! the same sequence with that stamp passed in, under its old signature.

#[path = "react_memory_merge_task.rs"]
pub mod memory_merge;
mod sequence;
mod stamp;

pub use agentic_ports::queued_run::{
    CHAT_RUN_KIND, ChatStart, ExecutionStamp, INTERRUPTED_MESSAGE, QueuedAnalyticsRun,
    RunExecution, Settled, admission, chat_run_spec, heartbeat, recorded_runtime,
};
pub use sequence::{attempt, beside_the_pipeline};
pub use stamp::AnalyticsExecutionStamp;
use std::sync::Arc;

use agentic_runtime::crud;
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};
use uuid::Uuid;

use crate::platform::PlatformContext;
use crate::{PipelineError, run_metadata};

/// Write the run, its analytics extension row and its `queued` Global entry,
/// atomically. Run row first: the extension row and the queue row both
/// reference it.
///
/// The run's `metadata` carries exactly what `PipelineBuilder::start` writes
/// for a run it inserts (`agent_id`, `thinking_mode`), then the host's keys. A
/// workspace preview's run is never seeded here: its platform holds every
/// write in the request's process, and a driver elsewhere has no such hold.
pub async fn seed_queued_analytics_run(
    db: &DatabaseConnection,
    run: &QueuedAnalyticsRun,
) -> Result<(), DbErr> {
    let mut metadata = serde_json::json!({
        "agent_id": run.agent_id,
        "thinking_mode": run.thinking_mode.to_db(),
    });
    run_metadata::merge(&mut metadata, &run.metadata);

    let txn = db.begin().await?;
    crud::insert_run(
        &txn,
        &run.run_id,
        &run.question,
        run.thread_id,
        "analytics",
        Some(metadata),
        run.workspace_id,
    )
    .await?;
    agentic_analytics::insert_run_meta(&txn, &run.run_id, &run.agent_id, run.thinking_mode.to_db())
        .await?;
    crud::enqueue_task(
        &txn,
        &run.run_id,
        &run.run_id,
        None,
        &run.spec,
        None,
        crud::TaskScope::Global,
    )
    .await?;
    txn.commit().await
}

/// Can `agent_id` be started in this workspace? The reads
/// `PipelineBuilder::start` makes before it inserts a run, and nothing else:
/// the agent's definition (compiled, or this node's working copy) and the
/// context documents it names. An error is the one the start would have
/// returned — `PipelineError::is_retryable` for "not compiled yet".
pub async fn check_analytics_agent(
    platform: &Arc<dyn PlatformContext>,
    agent_id: &str,
) -> Result<(), PipelineError> {
    let ctx_root = platform.context_root().await;
    crate::load_analytics_agent(platform.as_ref(), agent_id, ctx_root.path())
        .await
        .map(|_| ())
}

/// Which chat starts go on the queue, from what the request asked for.
///
/// A plain analytics chat does, started by a request that resolved who asked.
/// Everything else is built and driven in the request's process:
///
/// * **auto-accept**: the request asked for every question to be accepted,
///   which a queued run does not carry;
/// * **a workspace preview's** platform, which holds every write in that
///   process — a driver elsewhere has no such hold;
/// * **a start on a branch** (`?branch=`): its context is built on that
///   branch's working copy and revision, and a driver rebuilds the promoted
///   one, so the agent checked at the start is not the agent that would run;
/// * **no requester**: the only other context a driver has is its own, with no
///   subject.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatAdmission {
    pub auto_accept: bool,
    pub working_copy_branch: Option<String>,
}

impl ChatAdmission {
    /// The requester to run the chat as, when this start goes on the queue.
    pub fn queueable(&self, platform: &dyn PlatformContext) -> Option<crate::platform::Requester> {
        if self.auto_accept || self.working_copy_branch.is_some() || platform.is_workspace_preview()
        {
            return None;
        }
        platform.requester()
    }
}

/// Which agentic-workflow run starts go on the queue: one started for a
/// requester, not on a workspace preview's platform (it holds every write in
/// its own process) and not on a `?branch=` (its context is that branch's, and
/// a driver would rebuild the promoted one, so the file the request named is
/// not the file that would run). The rest keep their co-located coordinator.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomationAdmission {
    pub working_copy_branch: Option<String>,
}

impl AutomationAdmission {
    /// The requester to run the workflow as, when this start goes on the queue.
    pub fn queueable(&self, platform: &dyn PlatformContext) -> Option<crate::platform::Requester> {
        if self.working_copy_branch.is_some() || platform.is_workspace_preview() {
            return None;
        }
        platform.requester()
    }
}

/// Was `run_id` put on the Global queue — its root entry is not owned by a
/// scoped coordinator in the process that started it? True for a run a queued
/// start seeded and for one whose answer was already queued
/// ([`crate::queued_answer`]), whatever the entry's status now (a parked root's
/// claim is `completed`). False for a run driven in its request's process, and
/// for one with no entry.
pub async fn started_on_the_queue(db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr> {
    Ok(crud::get_queue_entry(db, run_id)
        .await?
        .is_some_and(|entry| !entry.scope_owned))
}

/// Is `run_id` held by the queue — a `Global` entry that is `queued` or
/// `claimed`, so a driver anywhere has it or is about to take it? Such a run is
/// that driver's to close on a cancel: it turns the durable flag into a proper
/// `cancelled` within about 5 s. A scoped entry belongs to a coordinator in the
/// process that started it, which answers for it there.
pub async fn held_by_the_queue(db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr> {
    Ok(crud::get_queue_entry(db, run_id)
        .await?
        .is_some_and(|entry| {
            !entry.scope_owned && matches!(entry.queue_status.as_str(), "queued" | "claimed")
        }))
}

/// Why [`queue_chat`] started nothing.
#[derive(Debug, thiserror::Error)]
pub enum QueueChatError {
    /// The agent cannot start: what `PipelineBuilder::start` would have said.
    #[error(transparent)]
    Agent(PipelineError),
    #[error("could not queue the chat: {0}")]
    Seed(DbErr),
}

/// Queue a chat: check its agent can start ([`check_analytics_agent`]), then
/// seed the run with its requester, its extension row and its `queued` Global
/// [`CHAT_RUN_KIND`] entry in one transaction. Returns the run id. Registers
/// nothing anywhere — see the module docs.
pub async fn queue_chat(
    db: &DatabaseConnection,
    platform: &Arc<dyn PlatformContext>,
    chat: ChatStart,
    requester: crate::platform::Requester,
) -> Result<String, QueueChatError> {
    check_analytics_agent(platform, &chat.agent_id)
        .await
        .map_err(QueueChatError::Agent)?;
    let run = QueuedAnalyticsRun {
        run_id: Uuid::new_v4().to_string(),
        workspace_id: chat.workspace_id,
        agent_id: chat.agent_id,
        question: chat.question,
        thread_id: chat.thread_id,
        thinking_mode: chat.thinking_mode,
        metadata: [(
            crate::platform::Requester::KEY.to_string(),
            requester.to_metadata(),
        )]
        .into_iter()
        .collect(),
        spec: chat_run_spec(),
    };
    seed_queued_analytics_run(db, &run)
        .await
        .map_err(QueueChatError::Seed)?;
    Ok(run.run_id)
}

/// The pipeline builder for a queued chat. The caller adds what differs
/// between the two drives: the request names no run (the insert is the
/// start's); a driver adds `existing_run`. `ChatStart` is `agentic-ports`'
/// since depth agentic-4 (B0), so this is a function here rather than its
/// method.
pub fn chat_builder(
    chat: &ChatStart,
    platform: Arc<dyn PlatformContext>,
) -> crate::PipelineBuilder {
    let mut builder = crate::PipelineBuilder::new(platform)
        .workspace_id(chat.workspace_id)
        .question(&chat.question)
        .thinking_mode(chat.thinking_mode)
        .recorded_runtime(chat.recorded_runtime.clone());
    if let Some(thread_id) = chat.thread_id {
        builder = builder.thread(thread_id);
    }
    builder.analytics(&chat.agent_id)
}

/// Close `run_id` as `cancelled` if it was put on the Global queue and no
/// driver ever took it; otherwise write nothing. Returns whether it closed.
///
/// For a cancel, after the durable flag is written. Left to its driver, a run
/// nothing will ever drive (a working-copy `compile` on a deployment with no
/// IDE node) stays `running` with a `queued` entry for good. "Never taken" is
/// one transaction, serialised against a driver by the run row's lock (the
/// lease is taken by an `UPDATE` of that row) and by the claim's own
/// `queue_status = 'queued'` predicate:
///
/// - the run is not terminal and holds no live lease: `driver_id` is null,
///   or its heartbeat is older than [`crud::DRIVER_LEASE_TTL_SECS`], the same
///   test `crud::try_acquire_driver` applies;
/// - its root entry is `Global` (`scope_owned = false`), `queued`, and has
///   `claim_count = 0`: a claim released back to the queue has been taken
///   once, so its driver may have written to the run.
///
/// The entry is cancelled by a conditional `UPDATE`: a claim that lands first
/// matches nothing here and wins, and the run is then left alone. Only when
/// it matched are the rest of the tree's live rows cancelled and the run
/// transitioned, so the two never disagree.
pub async fn close_if_never_claimed(db: &DatabaseConnection, run_id: &str) -> Result<bool, DbErr> {
    use sea_orm::{ConnectionTrait, DatabaseBackend, Statement};
    let txn = db.begin().await?;
    let pg = DatabaseBackend::Postgres;
    // Lock the run first: a driver taking the lease blocks on this row.
    let idle = txn
        .query_one_raw(Statement::from_sql_and_values(
            pg,
            "SELECT id FROM agentic_runs \
             WHERE id = $1 \
               AND COALESCE(task_status, '') <> ALL (ARRAY['done','failed','cancelled','timed_out']) \
               AND (driver_id IS NULL OR driver_heartbeat_at IS NULL \
                    OR driver_heartbeat_at < now() - make_interval(secs => $2)) \
             FOR UPDATE",
            [run_id.into(), (crud::DRIVER_LEASE_TTL_SECS as i32).into()],
        ))
        .await?;
    if idle.is_none() {
        return Ok(false);
    }
    let root = txn
        .execute_raw(Statement::from_sql_and_values(
            pg,
            "UPDATE agentic_task_queue SET queue_status = 'cancelled', updated_at = now() \
             WHERE task_id = $1 AND scope_owned = false \
               AND queue_status = 'queued' AND claim_count = 0",
            [run_id.into()],
        ))
        .await?;
    if root.rows_affected() != 1 {
        return Ok(false);
    }
    crud::cancel_queued_tasks_for_run(&txn, run_id).await?;
    crud::transition_run_in(
        &txn,
        run_id,
        "cancelled",
        None,
        None,
        Some("cancelled by user"),
    )
    .await?;
    txn.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ThinkingMode;

    fn run(metadata: serde_json::Value) -> agentic_runtime::entity::run::Model {
        let now = agentic_runtime::crud::now();
        agentic_runtime::entity::run::Model {
            id: "run-1".into(),
            question: "how did the stores do?".into(),
            answer: None,
            error_message: None,
            thread_id: Some(Uuid::new_v4()),
            source_type: Some("analytics".into()),
            metadata: Some(metadata),
            parent_run_id: None,
            schedule_id: None,
            task_status: Some("running".into()),
            task_metadata: None,
            attempt: 0,
            recovery_requested_at: None,
            driver_id: None,
            driver_heartbeat_at: None,
            cancel_requested_at: None,
            workspace_id: Uuid::new_v4(),
            created_at: now,
            updated_at: now,
        }
    }

    /// What the seed writes is what the driver reads back: the agent, the
    /// question, the thread, the workspace and the thinking mode.
    #[test]
    fn a_seeded_chat_reads_back_as_it_was_started() {
        for mode in [ThinkingMode::Auto, ThinkingMode::ExtendedThinking] {
            let row = run(serde_json::json!({
                "agent_id": "sales",
                "thinking_mode": mode.to_db(),
            }));
            let chat = ChatStart::from_run(&row).expect("readable");
            assert_eq!(
                chat,
                ChatStart {
                    workspace_id: row.workspace_id,
                    agent_id: "sales".into(),
                    question: row.question.clone(),
                    thread_id: row.thread_id,
                    thinking_mode: mode,
                    recorded_runtime: None,
                }
            );
        }
    }

    #[test]
    fn a_run_that_names_no_agent_is_not_a_chat() {
        for agent in [
            serde_json::json!(null),
            serde_json::json!(""),
            serde_json::json!(3),
        ] {
            let err =
                ChatStart::from_run(&run(serde_json::json!({ "agent_id": agent }))).unwrap_err();
            assert!(err.contains("no agent"), "{err}");
        }
    }

    #[test]
    fn a_requester_record_reads_back_as_written_and_a_broken_one_is_an_error() {
        let written = crate::platform::Requester {
            user_id: Uuid::new_v4(),
            role: Some("member".into()),
        };
        let metadata =
            serde_json::json!({ crate::platform::Requester::KEY: written.to_metadata() });
        assert_eq!(
            crate::platform::Requester::recorded(Some(&metadata)),
            Ok(Some(written))
        );
        assert_eq!(
            crate::platform::Requester::recorded(Some(&serde_json::json!({}))),
            Ok(None)
        );
        let broken = serde_json::json!({ crate::platform::Requester::KEY: { "user_id": "x" } });
        assert!(crate::platform::Requester::recorded(Some(&broken)).is_err());
    }
}
