//! `ctx.tasks.enqueue(fn, { key, delaySeconds?, ref? })` — a task for one of
//! the app's own functions, queued on the task queue in this run's environment
//! (app function tasks design, `internal-docs/2026-12-18-app-function-tasks-design.md`).
//!
//! A task is a wake-up, not a message: it carries the app's key and an
//! optional `ref`, never a body (a task row lives in Oxy's Postgres, and org
//! data does not). The run it starts is the target function's, as the system,
//! with `ctx.task = { key, ref, attempt, enqueuedBy }` and an empty request.
//!
//! **Checks, in order, each before anything is queued:** the host is not a
//! read-only one (a `readOnly` function is refused by the broker first; a
//! decision model's loaders reach here); the per-invocation cap
//! ([`MAX_TASK_ENQUEUES_PER_INVOCATION`]); the arguments (`function` names a
//! function, `key` is 1 to [`MAX_TASK_KEY_CHARS`] characters, `ref` at most
//! [`MAX_TASK_REF_CHARS`], `delaySeconds` a whole number from 0 to
//! [`MAX_TASK_DELAY_SECS`]); then the target: a function of **this** app (there
//! is no app argument) in the build this run's environment serves, which
//! declares `"task": true` there. No capability gates the caller, and no org
//! flag or environment switch: the target's opt-in is the gate, and the
//! worker admits the run by it again (`queued_admission`, trigger `task`).
//!
//! **The queue** is behind the project context's seam
//! ([`FunctionProjectContext::enqueue_app_function`]), whose body is
//! [`queue_task`]: keyed on (app, environment, function, key), so a live task
//! holding the key absorbs the enqueue (`deduped: true`), and refused with
//! `TaskQueueFull` past [`MAX_LIVE_TASKS`] live keyed tasks in the app's
//! environment. The retry policy is the target's `retries`, as for a cron fire.
//!
//! **A task's run waits.** Any task a task's run queues, whatever function it
//! names, starts no sooner than [`MIN_TASK_RUN_ENQUEUE_DELAY_SECS`] from now: a
//! smaller `delaySeconds` is raised to it, not refused. The answer's
//! `delaySeconds` is the delay the enqueue used.

use std::sync::atomic::Ordering;

use agentic_core::app_function_task::{AppFunctionTask, AppFunctionWake};
use agentic_core::task_queue::{MAX_DEDUPE_KEY_LEN, TaskQueue};
use oxy_custom_apps::env_resolve::resolve_function_environment;
use oxy_surface_core::custom_app_environment::AppEnvironment;
use oxy_surface_core::function_seam::{
    AppFunctionTaskError, AppFunctionTaskQueued, AppFunctionTaskStart, FunctionProjectContext,
};
use sea_orm::{ColumnTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, QueryFilter};
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::{HostError, ProjectFunctionHost};

/// The most characters a task key may have.
pub const MAX_TASK_KEY_CHARS: usize = 200;
/// The most characters a task's `ref` may have.
pub const MAX_TASK_REF_CHARS: usize = 200;
/// The longest `delaySeconds`: a day, as for a published event.
pub const MAX_TASK_DELAY_SECS: u64 = 86_400;
/// Enqueues one invocation may make; a wider fan-out is a design smell. Half
/// of [`MAX_LIVE_TASKS`], so one invocation cannot fill the app's live cap
/// alone.
pub const MAX_TASK_ENQUEUES_PER_INVOCATION: usize = 8;
/// Live (queued or running) tasks one app may hold in one environment: what
/// stops a function that queues itself with a fresh key on every run. A third
/// of the org's isolate cap (`DEFAULT_MAX_ORG_CONCURRENCY`, 48, in
/// `core-runtime/src/function_limits.rs`), so one app's tasks cannot hold all
/// of the org's isolates and starve its other functions.
pub const MAX_LIVE_TASKS: u64 = 16;
/// The shortest delay of any task a task's run queues: a task that enqueues
/// itself with no delay is a busy loop, and so are two that enqueue each other
/// (A's run queues B, B's run queues A), so the floor holds whatever function
/// the task names. A smaller `delaySeconds` is raised to this, not refused.
pub const MIN_TASK_RUN_ENQUEUE_DELAY_SECS: u64 = 5;

fn bad(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("TaskBadRequest: {why}"))
}

fn refused(why: impl std::fmt::Display) -> HostError {
    HostError::backend(format!("TaskRefused: {why}"))
}

/// The platform failed: the cause is logged, never handed to the app.
fn unavailable(cause: impl std::fmt::Display) -> HostError {
    tracing::error!(error = %cause, "ctx.tasks.enqueue failed on the platform side");
    HostError::backend("TaskUnavailable: the task could not be queued; try again")
}

/// What one `ctx.tasks.enqueue` asks, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequest {
    pub function: String,
    pub key: String,
    pub reference: Option<String>,
    pub delay_secs: u64,
}

/// A string member of `object`, `None` when absent or null.
fn string_member(object: &Map<String, Value>, key: &str) -> Result<Option<String>, HostError> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad(format!("`{key}` must be a string"))),
    }
}

/// Read and check an enqueue's arguments: `{ function, key, delaySeconds?, ref? }`.
pub fn read_request(payload: &Value) -> Result<TaskRequest, HostError> {
    let object = payload
        .as_object()
        .ok_or_else(|| bad("ctx.tasks.enqueue takes a function name and { key }"))?;
    let function = string_member(object, "function")?
        .filter(|f| !f.trim().is_empty())
        .ok_or_else(|| bad("the first argument must name one of this app's functions"))?;
    let key = string_member(object, "key")?
        .filter(|k| !k.is_empty())
        .ok_or_else(|| {
            bad("`key` is required: a live task with the same key absorbs the enqueue")
        })?;
    let chars = key.chars().count();
    if chars > MAX_TASK_KEY_CHARS {
        return Err(bad(format!(
            "`key` is {chars} characters; the limit is {MAX_TASK_KEY_CHARS}"
        )));
    }
    let reference = string_member(object, "ref")?;
    if let Some(chars) = reference.as_ref().map(|r| r.chars().count())
        && chars > MAX_TASK_REF_CHARS
    {
        return Err(bad(format!(
            "`ref` is {chars} characters; the limit is {MAX_TASK_REF_CHARS}. A task carries an id, not data: keep the data in the app's own store"
        )));
    }
    let delay_secs = match object.get("delaySeconds") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_u64()
            .filter(|s| *s <= MAX_TASK_DELAY_SECS)
            .ok_or_else(|| {
                bad(format!(
                    "`delaySeconds` must be a whole number from 0 to {MAX_TASK_DELAY_SECS}"
                ))
            })?,
    };
    Ok(TaskRequest {
        function,
        key,
        reference,
        delay_secs,
    })
}

/// Who asks: the host's facts, never the function's.
#[derive(Debug, Clone)]
pub struct TaskCaller {
    pub app_id: Uuid,
    /// The app's workspace, which the task's run belongs to.
    pub workspace_id: Uuid,
    /// The calling run's environment: the task runs there.
    pub environment: AppEnvironment,
    /// The calling function and its invocation, for `ctx.task.enqueuedBy`.
    pub function: String,
    pub invocation_id: Uuid,
    /// The calling invocation is itself a task's run (mode `task`).
    pub task_run: bool,
}

/// The delay the enqueue uses: the one asked, raised to
/// [`MIN_TASK_RUN_ENQUEUE_DELAY_SECS`] when a task's run queues it.
pub fn delay_for(caller: &TaskCaller, request: &TaskRequest) -> u64 {
    if caller.task_run {
        request.delay_secs.max(MIN_TASK_RUN_ENQUEUE_DELAY_SECS)
    } else {
        request.delay_secs
    }
}

/// Check the target and queue the task through `ctx`'s seam; answers
/// `{ taskId, deduped, delaySeconds }`, `delaySeconds` the delay used (see
/// [`delay_for`]). A join keeps the live task's own start.
pub async fn enqueue(
    db: &DatabaseConnection,
    ctx: &dyn FunctionProjectContext,
    caller: &TaskCaller,
    mut request: TaskRequest,
) -> Result<Value, HostError> {
    request.delay_secs = delay_for(caller, &request);
    let delay = request.delay_secs;
    let environment = caller.environment.name();
    let app = entity::apps::Entity::find_by_id(caller.app_id)
        .one(db)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| unavailable(format!("app {} not found", caller.app_id)))?;
    let resolved = resolve_function_environment(db, &app, &caller.environment)
        .await
        .map_err(unavailable)?;
    let build_id = resolved.build_id.ok_or_else(|| {
        refused(format!(
            "the {environment} environment serves no build of this app"
        ))
    })?;
    let name = &request.function;
    let function = entity::app_functions::Entity::find()
        .filter(entity::app_functions::Column::BuildId.eq(build_id))
        .filter(entity::app_functions::Column::Name.eq(&request.function))
        .one(db)
        .await
        .map_err(unavailable)?
        .ok_or_else(|| {
            refused(format!("this app has no function `{name}` in the build the {environment} environment serves"))
        })?;
    let manifest = function.manifest_json.as_ref();
    let declared = manifest
        .and_then(|m| m.get("task"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !declared {
        return Err(refused(format!(
            "function `{name}` is not marked `\"task\": true` in the build the {environment} environment serves (add it to its oxy-app.json entry)"
        )));
    }
    let policy = manifest.and_then(|m| {
        oxy_custom_apps_runtime::function_manifest::function_task_policy::<
            oxy_access::platform_access::PlatformActionSpecs,
        >(m)
    });
    let mut start = task_start(caller, request, policy)?;
    start.concurrency = manifest.and_then(|m| {
        oxy_custom_apps_runtime::function_manifest::function_concurrency::<
            oxy_access::platform_access::PlatformActionSpecs,
        >(m)
    });
    answer(
        ctx.enqueue_app_function(db, start).await,
        delay,
        &environment,
    )
}

/// The app's answer to an enqueue the queue took or refused.
fn answer(
    queued: Result<AppFunctionTaskQueued, AppFunctionTaskError>,
    delay: u64,
    environment: &str,
) -> Result<Value, HostError> {
    let (id, deduped) = match queued {
        Ok(AppFunctionTaskQueued::Queued(id)) => (id, false),
        Ok(AppFunctionTaskQueued::Joined(id)) => (id, true),
        Err(AppFunctionTaskError::Full { .. }) => {
            return Err(HostError::backend(format!(
                "TaskQueueFull: this app already has {MAX_LIVE_TASKS} live tasks in the {environment} environment, the limit; let some finish, or reuse a key"
            )));
        }
        Err(AppFunctionTaskError::Internal(cause)) => return Err(unavailable(cause)),
    };
    Ok(json!({ "taskId": id, "deduped": deduped, "delaySeconds": delay }))
}

/// The task to queue: trigger `task`, the caller's environment (none for
/// production, as every production task), the wake, and when it may start.
fn task_start(
    caller: &TaskCaller,
    request: TaskRequest,
    policy: Option<agentic_core::delegation::TaskPolicy>,
) -> Result<AppFunctionTaskStart, HostError> {
    let TaskRequest {
        function,
        key,
        reference,
        delay_secs,
    } = request;
    let mut task = AppFunctionTask::new(caller.app_id.to_string(), function);
    task.trigger = Some(
        oxy_custom_apps_runtime::function_trigger::FunctionJobTrigger::Task
            .as_str()
            .to_string(),
    );
    task.environment =
        (caller.environment != AppEnvironment::Production).then(|| caller.environment.name());
    task.traceparent = oxy_telemetry::propagation::current_traceparent();
    task.wake = Some(AppFunctionWake {
        key: key.clone(),
        reference,
        enqueued_by_function: caller.function.clone(),
        enqueued_by_invocation: caller.invocation_id.to_string(),
    });
    // The stored key escapes `:`, `/` and `%` and counts bytes, so a key
    // within the character limit can still be past the queue's.
    let spec = agentic_core::delegation::TaskSpec::Custom {
        kind: agentic_core::app_function_task::APP_FUNCTION_KIND.into(),
        payload: Value::Null,
    };
    let stored = agentic_runtime::app_function_queue::app_function_task_key(&spec, &task, &key);
    if stored.as_str().len() > MAX_DEDUPE_KEY_LEN {
        return Err(bad(
            "`key` is too long once stored with the app, environment and function; use a \
             shorter key, or fewer `:`, `/` and `%` in it",
        ));
    }
    let available_at = (delay_secs > 0).then(|| {
        let secs = i64::try_from(delay_secs).unwrap_or(i64::MAX);
        (chrono::Utc::now() + chrono::Duration::seconds(secs)).fixed_offset()
    });
    Ok(AppFunctionTaskStart {
        workspace_id: caller.workspace_id,
        policy,
        concurrency: None,
        task,
        key,
        available_at,
        live_cap: MAX_LIVE_TASKS,
    })
}

/// The body of [`FunctionProjectContext::enqueue_app_function`] over a task
/// queue: the production context's (over `oxy-server`'s queue), and a test's.
pub async fn queue_task(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    start: AppFunctionTaskStart,
) -> Result<AppFunctionTaskQueued, AppFunctionTaskError> {
    use agentic_runtime::app_function_queue::{
        AppFunctionSeed, KeyedEnqueue, SeededOnce, enqueue_app_function_task_capped,
    };
    let AppFunctionTaskStart {
        workspace_id,
        policy,
        concurrency,
        task,
        key,
        available_at,
        live_cap,
    } = start;
    let seed = AppFunctionSeed {
        workspace_id,
        policy,
        task,
        concurrency,
    };
    let keyed = KeyedEnqueue {
        available_at,
        key: &key,
        live_cap: Some(live_cap),
    };
    match enqueue_app_function_task_capped(db, queue, seed, keyed).await {
        Ok(SeededOnce::Queued(id)) => Ok(AppFunctionTaskQueued::Queued(id)),
        Ok(SeededOnce::Joined(id)) => Ok(AppFunctionTaskQueued::Joined(id)),
        Ok(SeededOnce::Full(live)) => Err(AppFunctionTaskError::Full { live }),
        Err(e) => Err(AppFunctionTaskError::Internal(e.to_string())),
    }
}

impl ProjectFunctionHost {
    /// `ctx.tasks.enqueue`; see the module docs.
    pub(super) async fn serve_tasks_enqueue(&self, payload: Value) -> Result<Value, HostError> {
        if self.reads_only {
            return Err(refused(
                "a read-only function or a decision model's loader queues no task",
            ));
        }
        let made = self.tasks_enqueued.fetch_add(1, Ordering::Relaxed) + 1;
        if made > MAX_TASK_ENQUEUES_PER_INVOCATION {
            return Err(HostError::backend(format!(
                "TaskEnqueueLimit: this invocation exceeded the {MAX_TASK_ENQUEUES_PER_INVOCATION}-enqueue limit of ctx.tasks.enqueue"
            )));
        }
        let request = read_request(&payload)?;
        let caller = TaskCaller {
            app_id: self.app_id,
            workspace_id: self.project_id,
            environment: self.policy.environment().clone(),
            function: self.identity.function_name.clone(),
            invocation_id: self.identity.invocation_id,
            task_run: self.identity.mode
                == oxy_custom_apps_runtime::function_trigger::FunctionJobTrigger::Task.as_str(),
        };
        enqueue(&self.db, self.proj_ctx.as_ref(), &caller, request).await
    }
}

#[cfg(test)]
#[path = "tasks_op_tests.rs"]
mod tests;
