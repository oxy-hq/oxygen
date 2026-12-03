//! The on-demand and scheduled seeds of the two platform daemons a schedule
//! row drives: a workspace's health eval and its pre-aggregation cycle.
//!
//! Out of `agentic_pipeline::scheduler` (depth agentic-4, A2), which
//! re-exports every item here at its old path; its ticks, which CAS-advance
//! the rows and then seed through here, stay with the other ticks. Beside
//! [`super::start_preagg_cycle_run`], the preagg seed already here.

use agentic_core::task_queue::TaskQueue;
use sea_orm::{
    ColumnTrait, DatabaseConnection, DatabaseTransaction, EntityTrait, QueryFilter,
    TransactionTrait,
};

use super::{
    HEALTH_SCHEDULE_NAME, PreaggFire, preagg_schedule_id, stamp_trigger_metadata,
    start_preagg_cycle_run,
};
use crate::lifecycle::crud::runs::insert_run_with_schedule;
use crate::lifecycle::entity::schedule;

/// One health eval to seed ([`start_health_eval_run`]): the workspace, the
/// schedule row it is attributed to (`None` for none), whether the smoke probes
/// run out of cadence, and the run's metadata.
#[derive(Debug, Clone)]
pub struct HealthEvalFire<'a> {
    pub workspace_id: uuid::Uuid,
    pub schedule_id: Option<&'a str>,
    pub force_smoke: bool,
    pub metadata: Option<serde_json::Value>,
}

/// Seed a `TaskScope::Global` run carrying the per-workspace health-eval Custom
/// task. The fleet's `HealthEvalTaskExecutor` (registered via the host's
/// `CustomTaskRegistry`) drains it and runs `run_eval_pass_single`.
///
/// The root task_id **must** equal the run_id, exactly like every other Global
/// seed (`start_automation_run` / `start_agent_run` / `start_airway_run` all do
/// `enqueue_task(db, &run_id, &run_id, …)`). The latency worker's pickup query
/// (`find_pending_global_runs`) and the run-scoped `DurableTransport::with_router`
/// both key the root off `task_id = run_id`; a root task with any other id is
/// invisible to both, so the run sits `running` forever (the original bug here,
/// where the id was `health_eval:{ws}:{fire_slot}`). Per-fire dedup is already
/// guaranteed upstream by `cas_advance_next_run`, and each fire mints a fresh
/// `run_id`, so no deterministic task_id is needed.
///
/// The run row is stamped with `schedule_id` (via `insert_run_with_schedule`,
/// like every other scheduled kind) so the per-job run-history query
/// (`WHERE schedule_id = $1`) surfaces scheduled fires under the job's "Recent
/// runs"; a plain `insert_run` leaves `schedule_id` NULL and the fire is
/// invisible on the job page even though it ran.
///
/// The task is queued through `queue`, on the run row's transaction.
pub async fn start_health_eval_run(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    fire: HealthEvalFire<'_>,
) -> Result<String, String> {
    use crate::lifecycle::crud::runs::insert_run;
    use agentic_core::delegation::TaskSpec;

    let HealthEvalFire {
        workspace_id,
        schedule_id,
        force_smoke,
        metadata,
    } = fire;

    let run_id = uuid::Uuid::new_v4().to_string();
    // The run row and its queue row commit together: a run committed alone is
    // "never started" to a booting server's cleanup, which fails it.
    let txn = db.begin().await.map_err(|e| e.to_string())?;
    // Scheduled fires stamp `schedule_id` so they surface under the job's run
    // history; an on-demand fire before the workspace's health row exists has no
    // schedule to attribute to and uses the plain insert.
    match schedule_id {
        Some(schedule_id) => insert_run_with_schedule(
            &txn,
            &run_id,
            HEALTH_SCHEDULE_NAME,
            None,
            "health_eval_workspace",
            metadata,
            schedule_id,
            workspace_id,
        )
        .await
        .map_err(|e| e.to_string())?,
        None => insert_run(
            &txn,
            &run_id,
            HEALTH_SCHEDULE_NAME,
            None,
            "health_eval_workspace",
            metadata,
            workspace_id,
        )
        .await
        .map_err(|e| e.to_string())?,
    }

    // `force_smoke` rides in the payload rather than a separate task kind: the
    // work is the same eval pass, and the executor is the only thing that needs
    // to know the probes were asked for out of cadence. Absent → false, so a task
    // enqueued by an older instance mid-deploy still deserializes.
    let spec = TaskSpec::Custom {
        kind: "health_eval_workspace".into(),
        payload: serde_json::json!({
            "workspace_id": workspace_id.to_string(),
            "force_smoke": force_smoke,
        }),
    };
    let task = agentic_core::task_queue::NewTask {
        task_id: &run_id,
        run_id: &run_id,
        parent_task_id: None,
        spec: &spec,
        policy: None,
        scope: agentic_core::airconductor::TaskScope::Global,
        available_at: None,
    };
    queue
        .enqueue(&txn, task)
        .await
        .map_err(|e| crate::run_retire::queue_db_err(e).to_string())?;
    txn.commit().await.map_err(|e| e.to_string())?;
    Ok(run_id)
}

/// Enqueue an on-demand (operator-triggered) health eval for one workspace and
/// return its `run_id` for status polling.
///
/// Mirrors the scheduled fire path — seeds a `TaskScope::Global`
/// `health_eval_workspace` Custom task drained by the worker fleet's
/// `HealthEvalTaskExecutor` — so the heavy eval (Postgres signals + live Toast
/// reconciliation) runs off the HTTP handler and survives instance death, rather
/// than blocking the request inline. Stamps the run with the workspace's health
/// `schedule_id` when one exists so manual runs surface under the job's run
/// history alongside scheduled fires; before the workspace's first compile there
/// is no row to attribute to and the run is inserted unattributed.
///
/// `force_smoke` asks the eval to run the workspace's smoke probes even if their
/// (default 6h) cadence has not elapsed — the admin Health tab's "Run smoke test"
/// button. It cannot switch the probes *on*: a workspace with
/// `smoke_test: { enabled: false }` still runs none.
pub async fn enqueue_health_eval(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    workspace_id: uuid::Uuid,
    force_smoke: bool,
) -> Result<String, String> {
    let schedule_id = schedule::Entity::find()
        .filter(schedule::Column::TargetKind.eq("health_eval"))
        .filter(schedule::Column::TargetRef.eq(workspace_id.to_string()))
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .one(db)
        .await
        .map_err(|e| e.to_string())?
        .map(|r| r.id);
    let fire = HealthEvalFire {
        workspace_id,
        schedule_id: schedule_id.as_deref(),
        force_smoke,
        metadata: None,
    };
    start_health_eval_run(db, queue, fire).await
}

/// "Run now" on a workspace's `health_eval` schedule row: the same queued
/// `health_eval_workspace` task a scheduled fire enqueues, attributed to that
/// row and stamped `trigger: manual` so the run history tells the two apart.
/// It honours the workspace's smoke cadence like any fire of the schedule;
/// forcing the probes is the Health tab's "Run smoke test"
/// ([`enqueue_health_eval`] with `force_smoke`).
pub async fn enqueue_health_eval_run_now(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    workspace_id: uuid::Uuid,
    schedule_id: &str,
) -> Result<String, String> {
    let mut metadata = serde_json::json!({});
    stamp_trigger_metadata(&mut metadata, &Some("manual".into()), &None, &None);
    let fire = HealthEvalFire {
        workspace_id,
        schedule_id: Some(schedule_id),
        force_smoke: false,
        metadata: Some(metadata),
    };
    start_health_eval_run(db, queue, fire).await
}

/// Enqueue an on-demand (operator-triggered) preagg cycle for one workspace and
/// return its `run_id` for status polling — the IDE's "Rebuild" / "Rebuild all"
/// buttons. Always `force: true`: pressing the button is the operator's answer
/// to "is it stale", so the cycle rebuilds `target` (or everything, if `target`
/// is `None`) regardless of what the refresh key says.
///
/// Mirrors [`enqueue_health_eval`]'s shape — attributes the run to the
/// workspace's `preagg_cycle` schedule row when one exists (so a manual click
/// surfaces under the same run history as a scheduled fire), unattributed
/// otherwise (before the workspace's first compile, or when pre-aggregation is
/// disabled entirely, there is no row to attribute to — an operator can still
/// force one rollup ad hoc).
pub async fn enqueue_preagg_cycle(
    db: &DatabaseConnection,
    queue: &dyn TaskQueue<DatabaseTransaction>,
    workspace_id: uuid::Uuid,
    target: Option<(String, String)>,
) -> Result<String, String> {
    let schedule_id = preagg_schedule_id(db, workspace_id).await?;
    let fire = PreaggFire {
        workspace_id,
        schedule_id: schedule_id.as_deref(),
        force: true,
        target,
        trigger: "manual",
    };
    start_preagg_cycle_run(db, queue, fire).await
}
