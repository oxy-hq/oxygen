//! Queueing a compile task: the run row and one durable compile task
//! ([`crate::task::CompileTask`]) on the global queue. The staging branch compile (`compile_request`) is the
//! caller. The IDE's Compile button and its status read, which compiled and
//! described the working copy, were removed with the IDE.

use http::StatusCode;
use sea_orm::TransactionTrait;
use uuid::Uuid;

/// Materialise the run row and enqueue one durable compile task on the
/// global queue, for the staging branch compile (never promoted). Returns the
/// task id, which is also the run id (compile is 1:1, no fan-out).
pub(crate) async fn enqueue_compile_task(
    db: &sea_orm::DatabaseConnection,
    workspace_id: Uuid,
    git_sha: &str,
    branch: &str,
    kind: oxy_compile::RevisionKind,
    promote: bool,
) -> Result<String, (StatusCode, String)> {
    let task_id = Uuid::new_v4().to_string();
    let spec = crate::task::CompileTask {
        git_sha: Some(git_sha.to_string()),
        branch: Some(branch.to_string()),
        promote,
        ..crate::task::CompileTask::new(workspace_id, kind)
    }
    .to_spec()
    .map_err(|e| {
        tracing::error!(error = %e, "compile: the task does not store");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to register compile run".into(),
        )
    })?;

    // `agentic_task_queue.run_id` has a FK to `agentic_runs.id`; the
    // task insert below fails with `agentic_task_queue_run_id_fkey`
    // unless we materialise the run row first. Task and run share the
    // same UUID for compile tasks (1:1, no fan-out). Both commit in one
    // transaction: a run committed alone is "never started" to a booting
    // server's cleanup, which fails it.
    let txn = db.begin().await.map_err(|e| {
        tracing::error!(?e, "compile: begin failed");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to register compile run".into(),
        )
    })?;
    agentic_runtime::crud::insert_run(
        &txn,
        &task_id,
        &format!("compile {} @ {git_sha}", kind.as_str()),
        None,
        "compile",
        Some(serde_json::json!({
            "workspace_id": workspace_id,
            "git_sha": git_sha,
            "branch": branch,
            "kind": kind.as_str(),
        })),
        workspace_id,
    )
    .await
    .map_err(|e| {
        tracing::error!(?e, "compile: insert_run failed");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to register compile run".into(),
        )
    })?;

    agentic_runtime::crud::enqueue_task(
        &txn,
        &task_id,
        &task_id,
        None,
        &spec,
        None,
        agentic_runtime::orchestrator::crud::queue::TaskScope::Global,
    )
    .await
    .map_err(|e| {
        tracing::error!(?e, "compile: enqueue failed");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to enqueue compile task".into(),
        )
    })?;
    txn.commit().await.map_err(|e| {
        tracing::error!(?e, "compile: commit failed");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to enqueue compile task".into(),
        )
    })?;
    Ok(task_id)
}
