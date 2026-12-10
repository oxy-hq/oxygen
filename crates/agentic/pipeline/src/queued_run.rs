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
//! vocabulary, are `agentic_runtime::queued_run`'s, re-exported here at their
//! old paths. The stamp the sequence takes a run with is the analytics
//! domain's, so ports takes it as the `ExecutionStamp` port and
//! [`AnalyticsExecutionStamp`] is its implementation. [`attempt`] here is
//! the same sequence with that stamp passed in, under its old signature.

#[path = "react_memory_merge_task.rs"]
pub mod memory_merge;
mod sequence;
mod stamp;

use agentic_core::task_queue::{NewTask, TaskQueue};
pub(crate) use agentic_runtime::queued_run::recorded_runtime;
pub use agentic_runtime::queued_run::{
    CHAT_RUN_KIND, ChatStart, INTERRUPTED_MESSAGE, QueuedAnalyticsRun, chat_run_spec,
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
    crate::drivers::TASK_QUEUE
        .enqueue(
            &txn,
            NewTask {
                task_id: &run.run_id,
                run_id: &run.run_id,
                parent_task_id: None,
                spec: &run.spec,
                policy: None,
                scope: agentic_core::airconductor::TaskScope::Global,
                available_at: None,
            },
        )
        .await
        .map_err(crate::drivers::queue_db_err)?;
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

/// Which starts go on the queue, and the queue reads and close a transport
/// makes: `agentic-runtime`'s (by way of `agentic-ports`, depth agentic-4) (B1), re-exported at their old
/// paths. They read the runtime's queue and run rows only.
pub use agentic_runtime::queued_run::{
    AutomationAdmission, ChatAdmission, QueueChatError, close_if_never_claimed, held_by_the_queue,
};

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
/// start's); a driver adds `existing_run`. `ChatStart` is `agentic-runtime`'s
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
