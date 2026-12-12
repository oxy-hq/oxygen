//! The queue-facing side of a commit compile: how one is enqueued, and what
//! the compile worker calls to get its tree.

use std::time::Instant;

use std::time::Duration;

use agentic_core::airconductor::TaskScope;
use agentic_core::delegation::{BackoffStrategy, RetryPolicy, TaskPolicy};
use agentic_core::task_kind::COMPILE_GIT_SOURCE_TYPE;
use agentic_core::task_queue::NewTask;
use oxy_compile::request::CommitCompile;
use oxy_telemetry::metrics::record;
use sea_orm::{DatabaseConnection, DbErr, TransactionTrait};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::task_queue::{OnQueue, queue_db_err};

use super::{CommitSource, CompileGitError, FetchedTree, RETRYABLE_MARKER, fetch};

/// Queue a compile of commit `git_sha` as a `kind` revision, for any pod to
/// run. Returns the task id, which is also the run id.
///
/// The run is stamped [`COMPILE_GIT_SOURCE_TYPE`], which is the whole reason a
/// worker will take it: selection matches on `source_type`, and a worker
/// declines `compile`. The task payload stays a compile task
/// ([`crate::task::CompileTask`], stored under the `compile` tag), so the
/// queries that find "a compile for this workspace" by `spec->>'type'` see
/// both kinds and the index that serves them still applies.
///
/// Does not validate `git_sha` or the workspace's remote: the worker does, and
/// fails the task with a typed message. A caller with a person on the other
/// end should check first ([`super::commit_sha`]) and answer them directly.
///
/// `promote` is only a request: the compiler promotes a `main` revision and no
/// other kind, whatever is asked here.
pub async fn enqueue(
    on: OnQueue<'_>,
    workspace_id: Uuid,
    commit: CommitCompile<'_>,
) -> Result<String, DbErr> {
    let CommitCompile {
        git_sha,
        branch,
        kind,
        promote,
    } = commit;
    let task_id = Uuid::new_v4().to_string();
    let spec = crate::task::CompileTask {
        git_sha: Some(git_sha.to_string()),
        branch: branch.map(str::to_string),
        promote,
        from_git: true,
        ..crate::task::CompileTask::new(workspace_id, kind)
    }
    .to_spec()
    .map_err(|e| DbErr::Custom(format!("compile task does not store: {e}")))?;
    // `agentic_task_queue.run_id` references `agentic_runs.id`, so the run row
    // comes first. One task per run: a compile does not fan out. Both commit in
    // one transaction: a run committed alone is "never started" to a booting
    // server's cleanup, which fails it.
    let txn = on.db.begin().await?;
    agentic_runtime::crud::insert_run(
        &txn,
        &task_id,
        &format!("compile {} ({git_sha}) from git", kind.as_str()),
        None,
        COMPILE_GIT_SOURCE_TYPE,
        Some(serde_json::json!({
            "workspace_id": workspace_id,
            "git_sha": git_sha,
            "branch": branch,
            "kind": kind.as_str(),
        })),
        workspace_id,
    )
    .await?;
    on.queue
        .enqueue(
            &txn,
            NewTask {
                task_id: &task_id,
                run_id: &task_id,
                parent_task_id: None,
                spec: &spec,
                policy: None,
                scope: TaskScope::Global,
                available_at: None,
            },
        )
        .await
        .map_err(queue_db_err)?;
    txn.commit().await?;
    Ok(task_id)
}

/// How an automatically queued commit compile retries a failure that may pass:
/// GitHub, the token mint, or Postgres being briefly unavailable.
///
/// The queue honours it, not a loop of ours: the failed claim goes back to
/// `queued` behind its backoff, on the same row and run, so the compile is
/// still "in flight" to the deduped enqueue the whole time and no trigger
/// queues a second one beside it. Five retries after 15 s, 30 s, 1 m, 2 m and
/// 4 m is about 8 minutes of outage ridden out; after that the task fails for
/// good and the failure backoff of the enqueue takes over.
///
/// Matches only [`RETRYABLE_MARKER`]. A failure a person has to fix (no remote,
/// a refused token, a commit GitHub does not have, an oversized tree) is final
/// on the first attempt, and so is a compile that ran and failed.
pub fn retry_policy() -> TaskPolicy {
    TaskPolicy {
        retry: Some(RetryPolicy {
            max_retries: 5,
            backoff: BackoffStrategy::Exponential {
                initial_delay_ms: Duration::from_secs(15).as_millis() as u64,
                max_delay_ms: Duration::from_secs(4 * 60).as_millis() as u64,
            },
            retry_on: vec![format!("{RETRYABLE_MARKER}]")],
        }),
        fallback_targets: Vec::new(),
    }
}

/// Fetch the commit a claimed `compile_git` task names. `Err` is the task's
/// failure message ([`CompileGitError::task_failure`]).
///
/// Cancelling `cancel` abandons the fetch; the half-written directory goes
/// with it. Records `oxy_compile_fetch_duration_seconds` either way.
pub async fn fetch_for_task(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: Option<&str>,
    cancel: &CancellationToken,
) -> Result<FetchedTree, String> {
    let started = Instant::now();
    let fetched = tokio::select! {
        result = resolve_and_fetch(db, workspace_id, git_sha) => result.map_err(|e| {
            tracing::warn!(
                %workspace_id,
                code = e.code(),
                retryable = e.is_retryable(),
                error = %e,
                "compile from git: could not fetch the commit"
            );
            e.task_failure()
        }),
        () = cancel.cancelled() => {
            Err("compile from git cancelled while fetching the commit".to_string())
        }
    };
    let seconds = started.elapsed().as_secs_f64();
    record::compile_fetch_duration(fetched.is_ok(), seconds);
    if let Ok(tree) = &fetched {
        tracing::info!(
            %workspace_id,
            files = tree.unpacked.files,
            bytes = tree.unpacked.bytes,
            links_skipped = tree.unpacked.links_skipped,
            seconds,
            "compile from git: fetched the commit"
        );
    }
    fetched
}

async fn resolve_and_fetch(
    db: &DatabaseConnection,
    workspace_id: Uuid,
    git_sha: Option<&str>,
) -> Result<FetchedTree, CompileGitError> {
    let source = CommitSource::resolve(db, workspace_id, git_sha).await?;
    fetch(&source).await
}
