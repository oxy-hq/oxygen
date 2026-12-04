//! Queueing a custom-app function run: the run-now path, an environment's
//! run, and a host-built task (an event delivery, a delayed one).
//!
//! Out of `agentic_pipeline::scheduler` (depth agentic-4, A2), which
//! re-exports every item here at its old path. Entity/oxy-free: the host
//! resolves the app and its retry policy and passes plain values here.

use crate::run_retire::queue_db_err;
use crate::schedules::{ScheduleError, stamp_trigger_metadata};
use agentic_core::task_queue::{NewTask, TaskQueue};
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseTransaction, TransactionTrait};

/// One custom-app function run to queue outside any schedule
/// ([`enqueue_app_function_job`]): the function, the app's workspace, the
/// retry policy from its manifest, and what the run carries.
#[derive(Debug, Clone)]
pub struct AppFunctionJob<'a> {
    pub app_id: &'a str,
    pub function_name: &'a str,
    pub workspace_id: uuid::Uuid,
    pub policy: Option<agentic_core::delegation::TaskPolicy>,
    pub trigger: &'a str,
    /// Optional input params (JSON) handed to the isolate as its request body.
    /// `None` → empty body. Carried on the task so the worker replays it.
    pub input: Option<serde_json::Value>,
    /// W3C `traceparent` of the caller's span, when the enqueue happens inside
    /// a traced request (a run-now click). The executor links the worker's run
    /// to it — a *link*, not a parent, because the run is caused by the
    /// request but is not part of its latency. `None` from a cron tick.
    pub traceparent: Option<String>,
}

/// A host-built task to seed a run for ([`enqueue_app_function_task`]): the
/// workspace the run belongs to, the retry policy, and the payload.
#[derive(Debug, Clone)]
pub struct AppFunctionSeed {
    pub workspace_id: uuid::Uuid,
    pub policy: Option<agentic_core::delegation::TaskPolicy>,
    pub task: crate::app_function_task::AppFunctionTask,
}

/// Seed + enqueue a one-off background run of a custom-app Oxy Function,
/// outside any schedule — the "run this function as a job now" path (manual or
/// API trigger). Mirrors the scheduled `"function"` fire arm but carries no
/// `schedule_id`. Entity/oxy-free: the host resolves the app + its retry policy
/// (from the manifest) and passes plain values here. Returns the seeded
/// `run_id`, which the caller watches over the coordinator SSE like any run.
/// The task is queued through `queue`, on the run row's transaction.
pub async fn enqueue_app_function_job(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    job: AppFunctionJob<'_>,
) -> Result<String, ScheduleError> {
    enqueue_app_function_job_in(db, queue, job, None).await
}

/// [`enqueue_app_function_job`] for a run in a named app environment
/// (`app_environments.name`: `staging`, `dev-<handle>`). `None` is production
/// and writes exactly what the entry point above always wrote.
///
/// The name is carried twice. On the task payload
/// ([`AppFunctionTask::environment`](crate::app_function_task::AppFunctionTask))
/// it is what the worker runs the function in, and a worker never drops it:
/// the host refuses a task whose environment it cannot run rather than run it
/// on production. On the run's metadata
/// (`agentic_runtime::crud::RUN_ENVIRONMENT_KEY`) it is what the staff run
/// detail reports while the run is still queued — and what keeps the run out
/// of the workspace's own run feed and by-id reads, which are the customer's.
///
/// Entity/oxy-free like its sibling: the host has already decided that the
/// caller may run in that environment and that the function is one it runs
/// there; nothing here checks either.
pub async fn enqueue_app_function_job_in(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    job: AppFunctionJob<'_>,
    environment: Option<&str>,
) -> Result<String, ScheduleError> {
    let AppFunctionJob {
        app_id,
        function_name,
        workspace_id,
        policy,
        trigger,
        input,
        traceparent,
    } = job;
    // Carry the trigger so the executor records the invocation `mode` to match
    // (`manual` here) — the invocation history then agrees with the run's
    // stamped `metadata.trigger` — and the input params (if any) so the worker
    // replays them as the function's request body.
    let mut task = crate::app_function_task::AppFunctionTask::new(app_id, function_name);
    task.trigger = Some(trigger.to_string());
    task.input = input.filter(|v| !v.is_null());
    task.traceparent = traceparent;
    task.environment = environment.map(str::to_string);
    let seed = AppFunctionSeed {
        workspace_id,
        policy,
        task,
    };
    // The run row and its queue row commit together: a run committed alone is
    // "never started" to a booting server's cleanup, which fails it.
    let txn = db.begin().await.map_err(ScheduleError::Db)?;
    let run_id = enqueue_app_function_task(&txn, queue, seed).await?;
    txn.commit().await.map_err(ScheduleError::Db)?;
    Ok(run_id)
}

/// Seed a run for `seed.task` and queue it through `queue`: the body of
/// [`enqueue_app_function_job_in`], for a host that builds the payload itself
/// because it sets a field that entry point has no argument for
/// ([`AppFunctionTask::credential_token_id`](crate::app_function_task::AppFunctionTask)).
/// The run's metadata is stamped from the task's own `trigger` and
/// `environment`, so the two never disagree.
///
/// Takes any connection, so a caller can queue the run inside its own
/// transaction (the app events relay queues one per delivery with the rows
/// that record it).
pub async fn enqueue_app_function_task<C: ConnectionTrait + Sync>(
    db: &C,
    queue: &dyn TaskQueue<C>,
    seed: AppFunctionSeed,
) -> Result<String, ScheduleError> {
    seed_app_function_task(db, queue, seed, None).await
}

/// [`enqueue_app_function_task`] for a run not claimable before
/// `available_at`: a published event's `delaySeconds`.
pub async fn enqueue_app_function_task_at<C: ConnectionTrait + Sync>(
    db: &C,
    queue: &dyn TaskQueue<C>,
    seed: AppFunctionSeed,
    available_at: sea_orm::prelude::DateTimeWithTimeZone,
) -> Result<String, ScheduleError> {
    seed_app_function_task(db, queue, seed, Some(available_at)).await
}

async fn seed_app_function_task<C: ConnectionTrait + Sync>(
    db: &C,
    queue: &dyn TaskQueue<C>,
    seed: AppFunctionSeed,
    available_at: Option<sea_orm::prelude::DateTimeWithTimeZone>,
) -> Result<String, ScheduleError> {
    let AppFunctionSeed {
        workspace_id,
        policy,
        task,
    } = seed;
    let run_id = uuid::Uuid::new_v4().to_string();
    let mut metadata = serde_json::json!({});
    stamp_trigger_metadata(&mut metadata, &task.trigger, &None, &None);
    if let Some(name) = task.environment.as_deref() {
        metadata[crate::crud::RUN_ENVIRONMENT_KEY] = serde_json::Value::String(name.to_string());
    }
    crate::crud::insert_run(
        db,
        &run_id,
        &format!("fn:{}/{}", task.app_id, task.function_name),
        None,
        "app_function",
        Some(metadata),
        workspace_id,
    )
    .await
    .map_err(ScheduleError::Db)?;
    let spec = agentic_core::delegation::TaskSpec::Custom {
        kind: crate::app_function_task::APP_FUNCTION_KIND.into(),
        payload: task.to_payload(),
    };
    let new_task = NewTask {
        task_id: &run_id,
        run_id: &run_id,
        parent_task_id: None,
        spec: &spec,
        policy: policy.as_ref(),
        scope: agentic_core::airconductor::TaskScope::Global,
        available_at,
    };
    queue
        .enqueue(db, new_task)
        .await
        .map_err(|e| ScheduleError::Db(queue_db_err(e)))?;
    Ok(run_id)
}
