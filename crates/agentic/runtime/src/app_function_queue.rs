//! Queueing a custom-app function run: the run-now path, an environment's
//! run, and a host-built task (an event delivery, a delayed one).
//!
//! Out of `agentic_pipeline::scheduler` (depth agentic-4, A2), which
//! re-exports every item here at its old path. Entity/oxy-free: the host
//! resolves the app and its retry policy and passes plain values here.

use crate::run_retire::queue_db_err;
use crate::schedules::{ScheduleError, stamp_trigger_metadata};
use agentic_core::concurrency_group::{ConcurrencyGroup, GroupSpec};
use agentic_core::task_queue::{DedupeKey, Enqueued, NewTask, TaskQueue};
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
    /// The function's manifest `concurrency` block, when it is in a group
    /// (see [`AppFunctionSeed::concurrency`]).
    pub concurrency: Option<GroupSpec>,
}

/// A host-built task to seed a run for ([`enqueue_app_function_task`]): the
/// workspace the run belongs to, the retry policy, and the payload.
#[derive(Debug, Clone)]
pub struct AppFunctionSeed {
    pub workspace_id: uuid::Uuid,
    pub policy: Option<agentic_core::delegation::TaskPolicy>,
    pub task: crate::app_function_task::AppFunctionTask,
    /// The target's manifest `concurrency` block, resolved by the host beside
    /// its retry policy, when the function is in a group: the run is then
    /// written with the group's key and `max`, and the queue leases at most
    /// `max` of the group's runs in the app environment at once
    /// (`agentic_core::concurrency_group`). `None` is no group.
    pub concurrency: Option<GroupSpec>,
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
        concurrency,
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
        concurrency,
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

/// What [`enqueue_app_function_task_once`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeededOnce {
    /// This call queued a run; its id.
    Queued(String),
    /// A live task of the same function, environment and key was already
    /// queued or running; nothing was written. Its run's id.
    Joined(String),
    /// The app's environment already had as many live keyed tasks as the
    /// cap allows ([`enqueue_app_function_task_capped`]); nothing was
    /// written. How many it had, this one included.
    Full(u64),
}

/// The key a function task is deduplicated on: the app, the environment
/// (`production` when the task names none), the function and the caller's
/// key, in that order. Unique over live tasks only (`DedupeKey`): once the
/// task holding it finishes, the same key queues new work.
pub fn app_function_task_key(
    spec: &agentic_core::delegation::TaskSpec,
    task: &crate::app_function_task::AppFunctionTask,
    key: &str,
) -> DedupeKey {
    let environment = task.environment.as_deref().unwrap_or("production");
    DedupeKey::for_spec(spec, &[&task.app_id, environment, &task.function_name, key])
}

/// [`enqueue_app_function_task_at`] unless a live task of the same app,
/// environment and function already holds `key` ([`app_function_task_key`]):
/// then nothing is written and that task's run is named. The run row and its
/// queue row are written on one transaction, rolled back on a join, so a
/// joined call leaves no run behind.
pub async fn enqueue_app_function_task_once(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    seed: AppFunctionSeed,
    available_at: Option<sea_orm::prelude::DateTimeWithTimeZone>,
    key: &str,
) -> Result<SeededOnce, ScheduleError> {
    let keyed = KeyedEnqueue {
        available_at,
        key,
        live_cap: None,
    };
    enqueue_app_function_task_capped(db, queue, seed, keyed).await
}

/// How [`enqueue_app_function_task_capped`] queues its task: when it becomes
/// available (`None`: now), the key it is deduplicated on, and the live cap of
/// the app's environment (`None`: no cap).
#[derive(Debug, Clone, Copy)]
pub struct KeyedEnqueue<'a> {
    pub available_at: Option<sea_orm::prelude::DateTimeWithTimeZone>,
    pub key: &'a str,
    pub live_cap: Option<u64>,
}

/// The scope every task key of one app's environment is under
/// ([`app_function_task_key`] without its function and key): what its live
/// tasks are counted by.
pub fn app_function_task_scope(
    spec: &agentic_core::delegation::TaskSpec,
    task: &crate::app_function_task::AppFunctionTask,
) -> DedupeKey {
    let environment = task.environment.as_deref().unwrap_or("production");
    DedupeKey::for_spec(spec, &[&task.app_id, environment])
}

/// [`enqueue_app_function_task_once`], refused with [`SeededOnce::Full`] when
/// the task would make the app's environment hold more than `keyed.live_cap` live
/// keyed tasks. A key already held still joins its task, cap or no cap: that
/// adds nothing to the queue.
///
/// The count is read in the enqueue's own transaction, after the insert, so
/// it sees this task; two enqueues racing past the cap on separate replicas
/// can each see the other's row uncommitted as absent, so the cap is a bound
/// on a runaway loop, not an exact one.
pub async fn enqueue_app_function_task_capped(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    seed: AppFunctionSeed,
    keyed: KeyedEnqueue<'_>,
) -> Result<SeededOnce, ScheduleError> {
    let KeyedEnqueue {
        available_at,
        key,
        live_cap,
    } = keyed;
    let scope = live_cap.map(|cap| {
        let spec = agentic_core::delegation::TaskSpec::Custom {
            kind: crate::app_function_task::APP_FUNCTION_KIND.into(),
            payload: serde_json::Value::Null,
        };
        (app_function_task_scope(&spec, &seed.task), cap)
    });
    let txn = db.begin().await.map_err(ScheduleError::Db)?;
    let (run_id, seeded) =
        seed_app_function_task_keyed(&txn, queue, seed, available_at, Some(key)).await?;
    match seeded {
        Enqueued::Queued => {
            if let Some((scope, cap)) = scope {
                let live = queue
                    .count_live_under(&txn, &scope)
                    .await
                    .map_err(|e| ScheduleError::Db(queue_db_err(e)))?;
                if live > cap {
                    txn.rollback().await.map_err(ScheduleError::Db)?;
                    return Ok(SeededOnce::Full(live));
                }
            }
            txn.commit().await.map_err(ScheduleError::Db)?;
            Ok(SeededOnce::Queued(run_id))
        }
        Enqueued::Joined { run_id, .. } => {
            txn.rollback().await.map_err(ScheduleError::Db)?;
            Ok(SeededOnce::Joined(run_id))
        }
    }
}

async fn seed_app_function_task<C: ConnectionTrait + Sync>(
    db: &C,
    queue: &dyn TaskQueue<C>,
    seed: AppFunctionSeed,
    available_at: Option<sea_orm::prelude::DateTimeWithTimeZone>,
) -> Result<String, ScheduleError> {
    let (run_id, _) = seed_app_function_task_keyed(db, queue, seed, available_at, None).await?;
    Ok(run_id)
}

/// Seed the run and queue its task: with `key`, through `enqueue_once` on
/// [`app_function_task_key`], so a live task holding the key is joined
/// instead ([`Enqueued::Joined`]; the caller rolls its run row back).
async fn seed_app_function_task_keyed<C: ConnectionTrait + Sync>(
    db: &C,
    queue: &dyn TaskQueue<C>,
    seed: AppFunctionSeed,
    available_at: Option<sea_orm::prelude::DateTimeWithTimeZone>,
    key: Option<&str>,
) -> Result<(String, Enqueued), ScheduleError> {
    let AppFunctionSeed {
        workspace_id,
        policy,
        task,
        concurrency,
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
    let scope = crate::app_hold::app_scope(&task.app_id, task.environment.as_deref());
    crate::app_hold::stamp_app_scope(db, &run_id, &scope, &task.function_name)
        .await
        .map_err(ScheduleError::Db)?;
    stamp_concurrency_group(db, &run_id, &scope, concurrency.as_ref())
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
    let enqueued = match key {
        None => queue.enqueue(db, new_task).await.map(|()| Enqueued::Queued),
        Some(key) => {
            let key = app_function_task_key(&spec, &task, key);
            queue.enqueue_once(db, new_task, &key).await
        }
    }
    .map_err(|e| ScheduleError::Db(queue_db_err(e)))?;
    Ok((run_id, enqueued))
}

/// Write an app function root run's concurrency group
/// (`concurrency_key`, `concurrency_max`) when its function is in one, on the
/// connection that inserted it. The key is built from the run's `app_scope`,
/// the string `app_hold::app_scope` formatted and `app_hold::stamp_app_scope`
/// already wrote, so the scope has one format and one write. No group writes
/// nothing: the columns are NULL from the insert.
///
/// **Every insert of an `app_function` root calls both stamps**: the seed
/// above and the cron fire (`function_schedule::fire`). A root written
/// without them is in no group, so the queue would lease it past its group's
/// `max`, and in no app, so an app hold could not find it; `oxy-guards`'
/// `app_function_roots_carry_their_scope` fails when a third insert appears.
/// The columns are not on the entity (`agentic_runs` rows are read
/// everywhere, these only by the queue), so this is its own statement.
pub(crate) async fn stamp_concurrency_group<C: ConnectionTrait>(
    db: &C,
    run_id: &str,
    app_scope: &str,
    spec: Option<&GroupSpec>,
) -> Result<(), sea_orm::DbErr> {
    let Some(spec) = spec else {
        return Ok(());
    };
    let group = ConcurrencyGroup::in_scope(app_scope, spec);
    let max = i32::try_from(group.max).unwrap_or(i32::MAX);
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        sea_orm::DatabaseBackend::Postgres,
        "UPDATE agentic_runs SET concurrency_key = $1, concurrency_max = $2 WHERE id = $3",
        [group.key.into(), max.into(), run_id.into()],
    ))
    .await?;
    Ok(())
}
