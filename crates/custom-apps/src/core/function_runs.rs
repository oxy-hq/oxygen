//! A queued custom-app function run as the platform reads it, and what the
//! promote checks ask of the function runtime.
//!
//! **The platform's reading** ([`read_for_platform`]), with no caller and so
//! no reach question: the promote checks' `functions` check queued the run
//! itself (`oxy-api-custom-apps-build-checks`' `functions`) and reads back how
//! it ended, **which build it ran** and **how long the function took**.
//!
//! The run itself is read through the kernel `RunStore` port
//! (`agentic_core::run_store`, domain R7), whose adapter the caller hands in,
//! so this crate does not depend on the runtime that owns the run tables.
//! The build and the time are the invocation row's
//! (`app_function_invocations`), the one record of what actually ran. The
//! build matters because a queued run resolves its environment's build when the worker runs it, not when it was queued
//! (`build_id`). The time is the function's own (`duration_ms`), not how long
//! its run sat in the queue or how long anybody waited for it.
//!
//! **How any run reads** ([`effective_run_status`], [`attempt_invocation_id`]):
//! also the staff console's (`oxy-api-custom-apps`' `admin::apps::function_run`).
//! Here since domain CA3, with this file, which was `function_run::platform`.
//!
//! **Which function is a check** ([`manifest_marks_check`]), and **the port the
//! checks start one through** ([`CheckRuns`]): starting a run admits it the way
//! every queued run is admitted, which is the function runtime's, so the
//! checks ask it rather than name it.
//!
//! **The port every other caller queues a run through** ([`FunctionRuns`],
//! custom-apps split B4): a webhook delivery and the console's Run now ask the
//! function runtime to queue a run, and hear at once whether it was queued,
//! because their answer (`202`, the one `404`, a retryable `500`, the run's
//! id) depends on it.

use agentic_core::run_store::{RunStore, RunStoreError};
use sea_orm::{DatabaseConnection, EntityTrait};
use uuid::Uuid;

use crate::function_trigger::{Asked, TriggerError};

/// A run's effective status, its answer and error, and the invocation it
/// wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformRunReading {
    pub status: String,
    pub answer: Option<String>,
    pub error: Option<String>,
    pub invocation_id: Option<Uuid>,
    /// The build that invocation ran (`app_function_invocations.build_id`):
    /// the one the worker resolved when it ran the task, which is not the one
    /// the environment served when the run was queued if its pointer moved in
    /// between. `None` when the run wrote no invocation.
    pub ran_build: Option<Uuid>,
    /// How long the function itself ran, in milliseconds, as that invocation
    /// recorded it. `None` when the run wrote no invocation, or it has not
    /// finished.
    pub duration_ms: Option<u64>,
}

/// The build the invocation `invocation_id` ran, and how long it took.
async fn invocation_ran(
    db: &DatabaseConnection,
    invocation_id: Option<Uuid>,
) -> Result<Option<(Uuid, Option<i64>)>, sea_orm::DbErr> {
    use entity::app_function_invocations::{Column, Entity};
    use sea_orm::QuerySelect;
    let Some(invocation_id) = invocation_id else {
        return Ok(None);
    };
    Entity::find_by_id(invocation_id)
        .select_only()
        .column(Column::BuildId)
        .column(Column::DurationMs)
        .into_tuple()
        .one(db)
        .await
}

/// The run `run_id` as it stands, read through `runs` (the kernel `RunStore`
/// port); `None` for a run that does not exist.
pub async fn read_for_platform(
    db: &DatabaseConnection,
    runs: &dyn RunStore<DatabaseConnection>,
    run_id: &str,
) -> Result<Option<PlatformRunReading>, RunStoreError> {
    let Some(run) = runs.run_state(db, run_id).await? else {
        return Ok(None);
    };
    let queue_status = runs.queue_state(db, run_id).await?.map(|q| q.queue_status);
    let status = effective_run_status(run.task_status.as_deref(), queue_status.as_deref());
    let events = runs.events(db, run_id).await?;
    let invocation_id =
        attempt_invocation_id(events.iter().map(|e| (e.event_type.as_str(), &e.payload)));
    let ran = invocation_ran(db, invocation_id)
        .await
        .map_err(|e| RunStoreError {
            run_id: run_id.to_string(),
            source: Box::new(e),
        })?;
    Ok(Some(PlatformRunReading {
        status,
        answer: run.answer,
        error: run.error_message,
        invocation_id,
        ran_build: ran.map(|(build, _)| build),
        duration_ms: ran.and_then(|(_, took)| u64::try_from(took?).ok()),
    }))
}

/// The run's *effective* execution state for the UI. `insert_run` stamps
/// `task_status="running"` at enqueue time — before any worker claims the task —
/// so a run that is only *queued* would otherwise read as "running" (a silent
/// spinner if no worker is draining the queue). Consult the queue: a still-
/// `queued` task reports `queued` (waiting for a worker), a `dead` task (retries
/// exhausted) reports `failed`; a terminal run status always wins.
pub fn effective_run_status(run_status: Option<&str>, queue_status: Option<&str>) -> String {
    if let Some(s) = run_status
        && matches!(s, "done" | "failed" | "cancelled" | "timed_out")
    {
        return s.to_string();
    }
    match queue_status {
        Some("queued") => "queued".to_string(),
        Some("dead") => "failed".to_string(),
        _ => run_status.unwrap_or("running").to_string(),
    }
}

/// The invocation a run wrote: the last `app_function_completed` event's
/// (`run_scheduled_function` emits one per attempt, so the last is the attempt
/// whose outcome the run reports), else the last `app_function_invocation_started`.
///
/// **The fallback is the point.** An attempt whose worker loses its claim is
/// abandoned mid-run and never completes, so a dead-lettered run has only
/// `started` events — and the `running` row it left behind holds the call
/// trace that says what it was blocked on. Preferring `completed` keeps a
/// finished run reporting the attempt whose outcome it reports; falling back
/// makes the abandoned one reachable instead of reporting nothing.
pub fn attempt_invocation_id<'a>(
    events: impl Iterator<Item = (&'a str, &'a serde_json::Value)>,
) -> Option<Uuid> {
    let mut completed = None;
    let mut started = None;
    for (event_type, payload) in events {
        let id = (|| payload.get("invocation_id")?.as_str()?.parse::<Uuid>().ok())();
        match event_type {
            "app_function_completed" => completed = id.or(completed),
            "app_function_invocation_started" => started = id.or(started),
            _ => {}
        }
    }
    completed.or(started)
}

/// Whether a function's manifest entry marks it as a check. Absent,
/// non-boolean and `false` all mean no: the grant is to run what the app
/// DECLARED as a check, so anything the manifest does not say yes to is a no.
/// A manifest that is missing entirely is the same answer for the same reason.
///
/// The one reader of the flag for a decision. `FunctionManifestEntry` does not
/// carry it, so both the publish-token rule and the environment rule read the
/// row's raw `manifest_json` through here.
pub fn manifest_marks_check(manifest: Option<&serde_json::Value>) -> bool {
    manifest
        .and_then(|m| m.get("check"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Starts a build's check functions on staging, for the promote checks'
/// `functions` check (a required port: `oxy-server` hands the piece the
/// function runtime's adapter, `oxy-api-custom-apps`' `check_run`).
#[async_trait::async_trait]
pub trait CheckRuns: Send + Sync {
    /// Queue one run of the function `name` of `app_id` on staging, as a
    /// person's "run now" would be queued there (a manual run, which outside
    /// production must be a check), with no input and no sandbox agent token.
    /// The run's id, or why it was not queued, worded as the trigger words it.
    async fn queue_on_staging(
        &self,
        db: &DatabaseConnection,
        app_id: Uuid,
        name: &str,
    ) -> Result<String, String>;
}

/// Queues one run of a custom-app function, as asked: the function runtime's
/// trigger (`oxy-api-custom-apps`' `check_run::trigger`), which validates the
/// app, the environment's build and what the function declares there, then
/// seeds the run and its `app_function` task in one transaction. A required
/// port: `oxy-server` hands the surface the one adapter,
/// `QueuedFunctionRuns`.
///
/// The run itself is the queued task the function runtime's executor picks
/// up; only queueing it is synchronous, because the caller answers with it.
#[async_trait::async_trait]
pub trait FunctionRuns: Send + Sync {
    /// Queue a run of the function `name` of `app_id` with `input`, as
    /// `asked`. The run's id, or why it was not queued.
    async fn queue(
        &self,
        db: &DatabaseConnection,
        (app_id, name): (Uuid, &str),
        input: Option<serde_json::Value>,
        asked: Asked<'_>,
    ) -> Result<String, TriggerError>;
}
