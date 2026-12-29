//! Phase 2 scheduler: the periodic tick + schedule CRUD facade.
//!
//! Composition only — no execution logic. The tick reads due
//! `agentic_schedules` rows, CAS-advances `next_run_at`, and fires via the
//! existing seed fns with `TaskScope::Global` so the Phase-1 standalone
//! consumer drives them.
//!
//! - Exactly-once across replicas without leader election: the advance is
//!   a conditional UPDATE on the observed `next_run_at` (mirrors the
//!   `run_sequences` / driver-lease CAS idiom). Only the replica whose
//!   UPDATE affects one row fires the schedule.
//! - Misfire = run-once-then-resume: `next_run_at` is recomputed *strictly
//!   after now* ([`agentic_runtime::cron::next_occurrence_after`]), so
//!   missed slots during an outage collapse to one catch-up run.

use std::sync::Arc;

use agentic_core::hub_task::spawn_with_hub;
use agentic_runtime::cron::{
    count_occurrences_between, next_occurrence_after, occurrences_between,
};
use agentic_runtime::entity::schedule;
use agentic_runtime::lifecycle::crud::runs::{
    insert_run_with_schedule, update_run_done, update_run_failed,
};
use sea_orm::{
    ColumnTrait, ConnectionTrait, DatabaseBackend, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder, QuerySelect, Statement,
};
use uuid::Uuid;

use crate::agent_run::{StartAgentRequest, start_agent_run};
use crate::airway_run::{StartAirwayRequest, start_airway_run};
use crate::automation_run::{StartAutomationRequest, start_automation_run};
use crate::platform::PlatformContext;

// The schedule rows the compile worker reconciles, and the promote's
// preagg-cycle seed, live in `agentic_runtime::schedules` so
// `oxy-compile-runtime` reaches them without this facade. Re-exported here so
// every `agentic_pipeline::scheduler::…` path keeps working.
pub use agentic_runtime::schedules::{
    HEALTH_SCHEDULE_NAME, PREAGG_SCHEDULE_NAME, ScheduleError, ScheduleInput, create_schedule,
    enqueue_preagg_cycle_for_promote, health_interval_cron, next_after, reconcile_health_schedule,
    reconcile_preagg_schedule, stamp_trigger_metadata,
};
use agentic_runtime::schedules::{PreaggFire, start_preagg_cycle_run};

// The HTTP layer's CRUD and the daemons' seeds (`agentic_runtime::schedules`)
// and the custom-app function queue (`agentic_runtime::app_function_queue`),
// since depth agentic-4 (A2). The ones a crate in the workspace still names
// here stay re-exported at their old paths; the rest are this module's own
// imports (C1).
pub use agentic_runtime::app_function_queue::{
    enqueue_app_function_job, enqueue_app_function_job_in,
};
use agentic_runtime::schedules::{HealthEvalFire, start_health_eval_run};
pub use agentic_runtime::schedules::{
    delete_schedule, delete_workspace_schedules, enqueue_health_eval, enqueue_health_eval_run_now,
    enqueue_preagg_cycle, get_schedule, list_schedules, update_schedule,
};
use agentic_runtime::schedules::{next_run_for, record_fire_success, set_schedule_last_error};

/// Max `health_eval` rows a single [`tick_health_schedules`] pass will fire.
/// Bounds the enqueue burst after a long outage: when every workspace's
/// `next_run_at` has elapsed together, the oldest-due rows fire first
/// (`ORDER BY next_run_at ASC`) and the backlog drains over successive ticks
/// instead of one N-wide spike. Comfortably above the steady-state per-tick due
/// count (tick interval ≪ health interval, so only a small fraction is due each
/// pass), so it never throttles normal operation.
const MAX_HEALTH_FIRES_PER_TICK: u64 = 256;

// ── Run now ─────────────────────────────────────────────────────────────────

/// Fire a schedule out-of-band, now, without touching `next_run_at` (the
/// recurring cadence is unaffected). Returns the seeded run id.
pub async fn run_schedule_now(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    workspace: &dyn crate::WorkflowWorkspaceContext,
    id: &str,
) -> Result<String, ScheduleError> {
    let s = get_schedule(db, workspace_id, id).await?;
    // `manual` distinguishes operator-fired runs from `scheduled` (the tick)
    // and `backfill` (out-of-band replay) in the run log.
    match fire_schedule(db, workspace, &s, "manual").await {
        Ok(FireOutcome::Seeded(run_id)) => {
            record_fire_success(db, &s.id, &run_id).await;
            Ok(run_id)
        }
        // Operator pressed "Run now" while a load is already in flight. Not an
        // error and not a silent no-op: hand back the in-flight run so the UI
        // navigates to it. `record_fire_success` is deliberately skipped — no
        // new run was seeded, and stamping one would misreport the fire count.
        Ok(FireOutcome::SkippedAlreadyRunning(run_id)) => {
            tracing::info!(
                target: "scheduler",
                schedule_id = %s.id,
                run_id = %run_id,
                "run-now collapsed into the in-flight run (single-flight)"
            );
            Ok(run_id)
        }
        Err(e) => {
            set_schedule_last_error(db, &s.id, Some(&e)).await;
            Err(ScheduleError::Invalid(e))
        }
    }
}

// ── Tick ────────────────────────────────────────────────────────────────────

/// Run one scheduler pass for a single workspace. Returns the number of
/// schedules fired by *this* replica. Never errors out the caller —
/// per-schedule failures are logged and skipped so one bad row can't stall
/// the loop.
///
/// Scoped to `workspace_id` (§12 FU4b): airway targets resolve their
/// pipeline file on the supplied workspace's filesystem, so each
/// workspace's tick must be invoked with its own matching context.
pub async fn tick_schedules(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    workspace: &dyn crate::WorkflowWorkspaceContext,
) -> usize {
    let now = chrono::Utc::now().fixed_offset();
    let due = match schedule::Entity::find()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .filter(schedule::Column::Enabled.eq(true))
        .filter(schedule::Column::NextRunAt.lte(now))
        // Specialized tick functions own these kinds (`tick_monitor_schedules`,
        // `tick_health_schedules`, `tick_preagg_schedules`). `fire_schedule`
        // can in fact handle `preagg_cycle` — that arm exists so Run now works
        // — but the OWNER is still the specialized tick. Excluding all three
        // here prevents the generic tick from CAS-advancing their `next_run_at`
        // and then failing, or double-firing what the specialized tick is about
        // to claim — either of which starves that tick in the same pass (the
        // row would no longer be due).
        .filter(schedule::Column::TargetKind.is_not_in([
            "monitor_scan",
            "health_eval",
            "preagg_cycle",
        ]))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(target: "scheduler", error = %e, "tick: query due schedules failed");
            return 0;
        }
    };

    let mut fired = 0;
    for s in due {
        // Strictly-after-now → run-once-then-resume misfire policy.
        let next = match next_occurrence_after(&s.cron_expr, &s.timezone, chrono::Utc::now()) {
            Ok(n) => n.fixed_offset(),
            Err(e) => {
                tracing::warn!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "tick: bad cron/timezone; skipping (fix via CRUD)"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
                continue;
            }
        };

        // Count occurrences between the slot we're about to fire and
        // `now`. Anything in that open range was a slot the tick
        // skipped — the run-once-then-resume policy fires only the
        // due-since slot itself, so each occurrence past `s.next_run_at`
        // is a miss we want to surface (without changing the policy).
        // Capped at 1000 so a misconfigured five-second cron with a
        // multi-year gap doesn't lock the tick.
        let prev_due_utc = s.next_run_at.with_timezone(&chrono::Utc);
        let missed = count_occurrences_between(
            &s.cron_expr,
            &s.timezone,
            prev_due_utc,
            chrono::Utc::now(),
            1000,
        )
        .unwrap_or(0);

        // CAS: advance only if next_run_at still equals what we read. The
        // loser (another replica / concurrent tick) affects 0 rows and
        // skips — exactly-once fire. `missed_runs` and `last_missed_at`
        // are stamped in the same UPDATE so a single replica owns the
        // catch-up accounting too.
        let won = match db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "UPDATE agentic_schedules \
                 SET next_run_at = $1, \
                     last_fired_at = now(), \
                     missed_runs = missed_runs + $4, \
                     last_missed_at = CASE WHEN $4 > 0 THEN now() ELSE last_missed_at END, \
                     updated_at = now() \
                 WHERE id = $2 AND next_run_at = $3",
                [
                    next.into(),
                    s.id.clone().into(),
                    s.next_run_at.into(),
                    (missed as i32).into(),
                ],
            ))
            .await
        {
            Ok(r) => r.rows_affected() == 1,
            Err(e) => {
                tracing::error!(target: "scheduler", schedule_id = %s.id, error = %e, "tick: CAS failed");
                continue;
            }
        };
        if !won {
            continue;
        }
        if missed > 0 {
            // Warn only — policy is still "fire one, resume". The count
            // tells the user (via the UI) how many slots were skipped.
            tracing::warn!(
                target: "scheduler",
                schedule_id = %s.id,
                missed,
                schedule_name = %s.name,
                "tick: catch-up fire skipped {} occurrences (policy: run-once-then-resume)",
                missed,
            );
        }

        match fire_schedule(db, workspace, &s, "scheduled").await {
            Ok(FireOutcome::Seeded(rid)) => {
                fired += 1;
                tracing::info!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    run_id = %rid,
                    target_kind = %s.target_kind,
                    "tick: fired schedule (Global run seeded)"
                );
                record_fire_success(db, &s.id, &rid).await;
            }
            // The prior load is still running. `next_run_at` has already been
            // advanced, so this slot is simply dropped — same "fire one, resume"
            // policy the catch-up path uses for missed occurrences. Not counted
            // in `fired`, and `last_error` is left alone: a schedule that
            // out-paces its own load is operating normally, not failing.
            Ok(FireOutcome::SkippedAlreadyRunning(rid)) => {
                tracing::info!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    schedule_name = %s.name,
                    in_flight_run_id = %rid,
                    "tick: slot skipped — previous run still in flight (single-flight)"
                );
            }
            Err(e) => {
                // next_run_at was already advanced — the seed failed
                // (e.g. bad ref). The schedule keeps its cadence rather
                // than tight-looping on a bad row.
                tracing::error!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "tick: seed failed; schedule advanced, will retry next slot"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
            }
        }
    }

    fired
}

/// Run one scheduler pass for `monitor_scan` schedules in the given workspace.
/// Creates an `agentic_runs` row per due schedule and spawns the scan in a
/// background task so the tick loop is not blocked. The run is visible in
/// the coordinator immediately as "running".
/// Returns the number of schedules fired. Never errors the caller —
/// per-schedule failures are logged and skipped.
pub async fn tick_monitor_schedules(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    platform: Arc<dyn PlatformContext>,
) -> usize {
    let now = chrono::Utc::now().fixed_offset();
    let due = match schedule::Entity::find()
        .filter(schedule::Column::WorkspaceId.eq(workspace_id))
        .filter(schedule::Column::TargetKind.eq("monitor_scan"))
        .filter(schedule::Column::Enabled.eq(true))
        .filter(schedule::Column::NextRunAt.lte(now))
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(target: "scheduler", error = %e, "monitor tick: query failed");
            return 0;
        }
    };

    let mut fired = 0;
    for s in due {
        // Validate granularity before touching next_run_at — a misconfigured
        // row is a data error, not a transient failure, so we don't advance.
        let granularity = match s
            .variables
            .as_ref()
            .and_then(|v| v.get("granularity"))
            .and_then(|g| g.as_str())
        {
            Some(g) => g.to_string(),
            None => {
                set_schedule_last_error(db, &s.id, Some("missing granularity in variables")).await;
                continue;
            }
        };

        let next = match next_occurrence_after(&s.cron_expr, &s.timezone, chrono::Utc::now()) {
            Ok(n) => n.fixed_offset(),
            Err(e) => {
                tracing::warn!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "monitor tick: bad cron/timezone; skipping"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
                continue;
            }
        };

        let prev_due_utc = s.next_run_at.with_timezone(&chrono::Utc);
        let missed = count_occurrences_between(
            &s.cron_expr,
            &s.timezone,
            prev_due_utc,
            chrono::Utc::now(),
            1000,
        )
        .unwrap_or(0);

        // CAS-advance: exactly-once fire across replicas.
        let won = match db
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "UPDATE agentic_schedules \
                 SET next_run_at = $1, \
                     last_fired_at = now(), \
                     missed_runs = missed_runs + $4, \
                     last_missed_at = CASE WHEN $4 > 0 THEN now() ELSE last_missed_at END, \
                     updated_at = now() \
                 WHERE id = $2 AND next_run_at = $3",
                [
                    next.into(),
                    s.id.clone().into(),
                    s.next_run_at.into(),
                    (missed as i32).into(),
                ],
            ))
            .await
        {
            Ok(r) => r.rows_affected() == 1,
            Err(e) => {
                tracing::error!(target: "scheduler", schedule_id = %s.id, error = %e, "monitor tick: CAS failed");
                continue;
            }
        };
        if !won {
            continue;
        }
        if missed > 0 {
            tracing::warn!(
                target: "scheduler",
                schedule_id = %s.id,
                missed,
                "monitor tick: catch-up fire skipped {} occurrences (policy: run-once-then-resume)",
                missed,
            );
        }

        let run_id = Uuid::new_v4().to_string();
        let mut meta = serde_json::json!({ "granularity": granularity });
        stamp_trigger_metadata(&mut meta, &Some("scheduled".into()), &None, &None);
        if let Err(e) = insert_run_with_schedule(
            db,
            &run_id,
            &format!("Anomaly scan ({granularity})"),
            None,
            "monitor_scan",
            Some(meta),
            &s.id,
            workspace_id,
        )
        .await
        {
            tracing::error!(target: "scheduler", schedule_id = %s.id, error = %e, "monitor tick: failed to create run row; skipping enqueue");
            continue;
        }

        fired += 1;
        record_fire_success(db, &s.id, &run_id).await;

        // Spawn the scan as a background task so the tick loop advances
        // immediately. The run is already visible as "running" in the
        // coordinator; status is updated to done/failed when the scan finishes.
        let db_scan = db.clone();
        let platform_scan = platform.clone();
        let schedule_id_scan = s.id.clone();
        let run_id_scan = run_id.clone();
        let granularity_scan = granularity.clone();
        spawn_with_hub(async move {
            let Some(port) = platform_scan.as_monitor_scan_port() else {
                tracing::error!(target: "monitor_scan", run_id = %run_id_scan, "no MonitorScanPort available");
                let _ = update_run_failed(
                    &db_scan,
                    &run_id_scan,
                    "monitor scan not available in this deployment",
                )
                .await;
                return;
            };
            match port
                .run_monitor_scan(&db_scan, workspace_id, &granularity_scan)
                .await
            {
                Ok(summary) => {
                    tracing::info!(target: "monitor_scan", run_id = %run_id_scan, %summary, "scan complete");
                    let _ = update_run_done(&db_scan, &run_id_scan, &summary, None).await;
                }
                Err(e) => {
                    tracing::warn!(target: "monitor_scan", run_id = %run_id_scan, error = %e, "scan failed");
                    let _ = update_run_failed(&db_scan, &run_id_scan, &e).await;
                    set_schedule_last_error(&db_scan, &schedule_id_scan, Some(&e)).await;
                }
            }
        });
        tracing::info!(target: "monitor_scan", schedule_id = %s.id, run_id = %run_id, %granularity, "scan spawned");
    }

    fired
}

/// Fire due per-workspace `health_eval` schedule rows. Each row's `target_ref`
/// is a workspace id; for each due row this CAS-advances `next_run_at` (via the
/// interval sentinel) and **enqueues** a `TaskScope::Global`
/// `TaskSpec::Custom { kind: "health_eval_workspace", payload: { workspace_id } }`
/// onto the durable queue. The heavy eval runs on the worker/global-run fleet
/// (see `HealthEvalTaskExecutor`), not inline here. Never errors the caller —
/// per-schedule failures are logged and skipped.
pub async fn tick_health_schedules(db: &DatabaseConnection) -> usize {
    let now = chrono::Utc::now().fixed_offset();
    let due = match schedule::Entity::find()
        .filter(schedule::Column::TargetKind.eq("health_eval"))
        .filter(schedule::Column::Enabled.eq(true))
        .filter(schedule::Column::NextRunAt.lte(now))
        // Oldest-due first + a per-tick cap so a post-outage backlog (every
        // workspace elapsed at once) drains over several ticks rather than a
        // single N-wide enqueue spike.
        .order_by_asc(schedule::Column::NextRunAt)
        .limit(MAX_HEALTH_FIRES_PER_TICK)
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(target: "scheduler", error = %e, "health tick: query failed");
            return 0;
        }
    };
    if due.len() as u64 == MAX_HEALTH_FIRES_PER_TICK {
        tracing::info!(
            target: "health_eval",
            cap = MAX_HEALTH_FIRES_PER_TICK,
            "health tick hit per-tick fire cap; remaining due rows drain next tick"
        );
    }

    let mut fired = 0;
    for s in due {
        let next = match next_run_for(&s, chrono::Utc::now()) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "health tick: bad cadence; skipping"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
                continue;
            }
        };
        if !cas_advance_next_run(db, &s.id, s.next_run_at, next).await {
            // Another replica won the CAS race for this fire slot.
            continue;
        }
        let workspace_id = match s.target_ref.parse::<uuid::Uuid>() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "health tick: target_ref is not a workspace uuid; skipping"
                );
                set_schedule_last_error(db, &s.id, Some(&format!("bad target_ref: {e}"))).await;
                continue;
            }
        };
        // A scheduled fire never forces the probes: the smoke cadence is the
        // workspace's own, and overriding it here would bill every workspace the
        // agent-probe token cost on every eval pass.
        let fire = HealthEvalFire {
            workspace_id,
            schedule_id: Some(&s.id),
            force_smoke: false,
            metadata: None,
        };
        match start_health_eval_run(db, crate::drivers::TASK_QUEUE, fire).await {
            Ok(run_id) => {
                fired += 1;
                record_fire_success(db, &s.id, &run_id).await;
            }
            Err(e) => {
                tracing::warn!(
                    target: "scheduler",
                    schedule_id = %s.id,
                    error = %e,
                    "health tick: enqueue failed"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
            }
        }
    }
    fired
}

/// CAS-advance `next_run_at` for a schedule. Returns `true` only when this
/// replica's UPDATE affected exactly one row (exactly-once fire). The simple
/// shape (no missed-runs accounting) suits the singleton health row, which
/// catches up on the next tick regardless of how many slots were skipped.
async fn cas_advance_next_run(
    db: &DatabaseConnection,
    id: &str,
    observed: chrono::DateTime<chrono::FixedOffset>,
    next: chrono::DateTime<chrono::FixedOffset>,
) -> bool {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE agentic_schedules SET next_run_at = $1, last_fired_at = now(), \
         updated_at = now() WHERE id = $2 AND next_run_at = $3",
        [next.into(), id.to_string().into(), observed.into()],
    ))
    .await
    .map(|r| r.rows_affected() == 1)
    .unwrap_or(false)
}

/// Max `preagg_cycle` rows a single [`tick_preagg_schedules`] pass will fire.
const MAX_PREAGG_FIRES_PER_TICK: u64 = 256;

/// Fire due per-workspace `preagg_cycle` schedule rows. Mirrors
/// [`tick_health_schedules`] exactly: CAS-advances each due row's
/// `next_run_at`, then enqueues an unforced (`force: false`, `target: None`)
/// cycle — the executor still honors each rollup's own refresh key, so a
/// scheduled fire only rebuilds what's actually stale. Never errors the
/// caller; per-schedule failures are logged and skipped.
pub async fn tick_preagg_schedules(db: &DatabaseConnection) -> usize {
    let now = chrono::Utc::now().fixed_offset();
    let due = match schedule::Entity::find()
        .filter(schedule::Column::TargetKind.eq("preagg_cycle"))
        .filter(schedule::Column::Enabled.eq(true))
        .filter(schedule::Column::NextRunAt.lte(now))
        .order_by_asc(schedule::Column::NextRunAt)
        .limit(MAX_PREAGG_FIRES_PER_TICK)
        .all(db)
        .await
    {
        Ok(rows) => rows,
        Err(e) => {
            tracing::error!(target: "preagg", error = %e, "preagg tick: query failed");
            return 0;
        }
    };
    if due.len() as u64 == MAX_PREAGG_FIRES_PER_TICK {
        tracing::info!(
            target: "preagg",
            cap = MAX_PREAGG_FIRES_PER_TICK,
            "preagg tick hit per-tick fire cap; remaining due rows drain next tick"
        );
    }

    let mut fired = 0;
    for s in due {
        let next = match next_run_for(&s, chrono::Utc::now()) {
            Ok(n) => n,
            Err(e) => {
                tracing::warn!(
                    target: "preagg",
                    schedule_id = %s.id,
                    error = %e,
                    "preagg tick: bad cadence; skipping"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
                continue;
            }
        };
        if !cas_advance_next_run(db, &s.id, s.next_run_at, next).await {
            continue;
        }
        let workspace_id = match s.target_ref.parse::<uuid::Uuid>() {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(
                    target: "preagg",
                    schedule_id = %s.id,
                    error = %e,
                    "preagg tick: target_ref is not a workspace uuid; skipping"
                );
                set_schedule_last_error(db, &s.id, Some(&format!("bad target_ref: {e}"))).await;
                continue;
            }
        };
        let fire = PreaggFire {
            workspace_id,
            schedule_id: Some(&s.id),
            force: false,
            target: None,
            trigger: "scheduled",
        };
        match start_preagg_cycle_run(db, crate::drivers::TASK_QUEUE, fire).await {
            Ok(run_id) => {
                fired += 1;
                record_fire_success(db, &s.id, &run_id).await;
            }
            Err(e) => {
                tracing::warn!(
                    target: "preagg",
                    schedule_id = %s.id,
                    error = %e,
                    "preagg tick: failed to seed run"
                );
                set_schedule_last_error(db, &s.id, Some(&e)).await;
            }
        }
    }
    fired
}

// ── Shared firing ───────────────────────────────────────────────────────────

/// What a fire attempt actually did.
///
/// "Already running" is deliberately NOT an error: for a periodic ELT it is
/// the expected outcome whenever a load outruns its own cadence, and routing
/// it through the error arm would stamp `last_error` and paint the schedule
/// red for a system behaving exactly as designed. It collapses instead —
/// matching the existing CAS `next_run_at` policy, where missed slots fire
/// once rather than queueing up.
#[derive(Debug, Clone)]
pub enum FireOutcome {
    /// A new run was seeded.
    Seeded(String),
    /// Single-flight rejected this tick; carries the run already in flight.
    SkippedAlreadyRunning(String),
}

/// A custom app's row: a `function` or a `pipeline` one.
async fn fire_app(
    db: &DatabaseConnection,
    s: &schedule::Model,
    trigger: &str,
) -> Result<FireOutcome, String> {
    if s.target_kind == "pipeline" {
        fire_pipeline(db, s, trigger).await
    } else {
        fire_function(db, s, trigger).await
    }
}

/// A scheduled custom-app Oxy Function, in production or in a
/// non-production environment the row's `target_ref` names. The host-side
/// `AppFunctionTaskExecutor` (Custom-task registry) runs it under the
/// org-owner identity, after admitting it there; this arm stays entity/oxy-free
/// (`function_schedule`). While the app environment is held, a fire whose
/// predecessor is still waiting joins it: no new run, so it reads as skipped.
async fn fire_function(
    db: &DatabaseConnection,
    s: &schedule::Model,
    trigger: &str,
) -> Result<FireOutcome, String> {
    use crate::function_schedule::{Fire, fire};
    Ok(
        match fire(db, crate::drivers::TASK_QUEUE, s, trigger).await? {
            Fire::Queued(run_id) => FireOutcome::Seeded(run_id),
            Fire::Waiting(run_id) => FireOutcome::SkippedAlreadyRunning(run_id),
        },
    )
}

/// A pipeline row's fire: a new incremental run and its first page, or the
/// live run absorbs it, which then reads as skipped. The host's page executor
/// runs the pages; this arm stays entity/oxy-free.
async fn fire_pipeline(
    db: &DatabaseConnection,
    s: &schedule::Model,
    trigger: &str,
) -> Result<FireOutcome, String> {
    use agentic_runtime::pipeline_schedule::{Fire, fire};
    Ok(
        match fire(db, crate::drivers::TASK_QUEUE, s, trigger).await? {
            Fire::Started(id) => FireOutcome::Seeded(id.to_string()),
            Fire::Joined(id) => FireOutcome::SkippedAlreadyRunning(id.to_string()),
        },
    )
}

/// Seed a `TaskScope::Global` run for `s`. Shared by the tick and run-now;
/// caller picks the trigger label so the run log can distinguish
/// `scheduled` / `manual` / `backfill` at a glance.
async fn fire_schedule(
    db: &DatabaseConnection,
    workspace: &dyn crate::WorkflowWorkspaceContext,
    s: &schedule::Model,
    trigger: &str,
) -> Result<FireOutcome, String> {
    match s.target_kind.as_str() {
        "workflow" => {
            let req = StartAutomationRequest {
                workflow_ref: s.target_ref.clone(),
                variables: s.variables.clone(),
                retry_from_run_id: None,
                cache_enabled: false,
                invalidate_steps: None,
                invalidate_iterations: None,
                thread_id: None,
                schedule_id: Some(s.id.clone()),
                trigger: Some(trigger.to_string()),
                logical_date: None,
                retry_of: None,
            };
            start_automation_run(
                db,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            .map(FireOutcome::Seeded)
            .map_err(|e| e.to_string())
        }
        "airway" => {
            let req = StartAirwayRequest {
                pipeline_ref: s.target_ref.clone(),
                variables: s.variables.clone(),
                thread_id: None,
                resources: Vec::new(),
                schedule_id: Some(s.id.clone()),
                trigger: Some(trigger.to_string()),
                logical_date: None,
                retry_of: None,
                backfill_from: None,
                backfill_to: None,
            };
            match start_airway_run(
                db,
                workspace,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            {
                // May be a COALESCED id: since submit stopped refusing
                // contended callers, a tick landing while a run is already
                // queued gets that run's id back rather than an error. The
                // slot still collapses onto one run — the same end state
                // `SkippedAlreadyRunning` produced — but it is now recorded as
                // `Seeded`, so a schedule that used to show "skipped" shows the
                // run it joined instead.
                Ok(rid) => Ok(FireOutcome::Seeded(rid)),
                // Defensive only. `start_airway_run` no longer raises this:
                // contention coalesces at submit and defers at claim. Kept so a
                // future producer of `AlreadyRunning` cannot silently turn a
                // collapsed slot into a scheduler error.
                Err(crate::airway_run::AirwayRunError::AlreadyRunning { run_id, .. }) => {
                    Ok(FireOutcome::SkippedAlreadyRunning(run_id))
                }
                // NOTE: `Unavailable` deliberately has no arm here, and an
                // arm would not help. `tick_schedules` CAS-advances
                // `next_run_at` BEFORE calling this — that CAS is what makes
                // firing exactly-once across replicas — so by the time any
                // outcome is returned the slot is already gone, exactly as the
                // `SkippedAlreadyRunning` comment at the call site says. Making
                // a mid-deploy blip re-firable means re-arming `next_run_at` or
                // reversing the CAS/fire order, either of which risks the
                // double-fire the CAS exists to prevent. Left as a known gap:
                // a scheduled fire landing inside a compile window drops that
                // occurrence, and the next one runs normally.
                Err(e) => Err(e.to_string()),
            }
        }
        "agent" => {
            // validate_input guarantees `question` is present + non-empty
            // for agent schedules, but an old row could legally have NULL
            // — surface a clear error rather than panicking.
            let question = s.question.clone().ok_or_else(|| {
                "agent schedule has no question stored — re-save the schedule".to_string()
            })?;
            let req = StartAgentRequest {
                agent_id: s.target_ref.clone(),
                question,
                thread_id: None,
                schedule_id: Some(s.id.clone()),
                trigger: Some(trigger.to_string()),
                logical_date: None,
                retry_of: None,
            };
            start_agent_run(
                db,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            .map(FireOutcome::Seeded)
            .map_err(|e| e.to_string())
        }
        // A custom app's rows: a function's cron, or a pipeline's.
        "function" | "pipeline" => fire_app(db, s, trigger).await,
        // The per-workspace pre-aggregation cycle. Unlike `monitor_scan` /
        // `health_eval` — which the host runs inline and therefore special-cases
        // in its run-now handler — a preagg cycle is already a durable Custom
        // task, so it fires here like any other kind and the fleet's
        // `PreaggTaskExecutor` drains it.
        //
        // `force: false` deliberately: a run-now on the *schedule* is a manual
        // fire of the scheduled cadence, so it still honours each rollup's
        // refresh key and rebuilds only what is stale (same policy as the
        // health_eval run-now arm, which doesn't force smoke probes). Forcing a
        // rebuild regardless of staleness is the Semantic tab's Rebuild button,
        // which goes through `enqueue_preagg_cycle`.
        "preagg_cycle" => {
            // `target_ref` is the workspace uuid — same convention
            // `tick_preagg_schedules` reads.
            let workspace_id = s.target_ref.parse::<uuid::Uuid>().map_err(|e| {
                format!(
                    "preagg schedule target_ref must be a workspace uuid, got {:?}: {e}",
                    s.target_ref
                )
            })?;
            start_preagg_cycle_run(
                db,
                crate::drivers::TASK_QUEUE,
                PreaggFire {
                    workspace_id,
                    schedule_id: Some(&s.id),
                    force: false,
                    target: None,
                    trigger,
                },
            )
            .await
            .map(FireOutcome::Seeded)
        }
        // `backfill_schedule` rejects the system-managed kinds
        // (`monitor_scan`, `health_eval`, `preagg_cycle`) before it gets here,
        // so what remains really is unrecognised.
        other => Err(format!("unknown target_kind {other:?}")),
    }
}

// ── Backfill ────────────────────────────────────────────────────────────────
//
// Fill in runs for cron slots the operator wants to replay — typically
// the missing-slot gaps the dashboard surfaces. Each seeded run carries:
//
//   * `schedule_id` — first-class column linking it to the originating job,
//   * `metadata.trigger = "backfill"` — distinguishes it from `scheduled` /
//     `manual` runs in the run log,
//   * `metadata.logical_date` — the cron-scheduled time being replayed,
//     so date-aware downstream logic can use the intended fire time
//     rather than `now()`.

// A schedule backfill's request and result: `agentic-runtime`'s (by way of `agentic-ports`) since depth
// agentic-4 (B1). The request stays re-exported at its old path.
pub use agentic_runtime::schedule_fire::BackfillRequest;
use agentic_runtime::schedule_fire::BackfillResult;

/// Maximum number of slots a single backfill request may seed. Bounds the
/// blast radius — if an operator requested a year of a 1-minute cron we'd
/// otherwise enqueue 525,600 runs in one call.
const BACKFILL_MAX_OCCURRENCES: usize = 500;

/// Seed one run per cron occurrence in `[from, to]`, tagged as backfill.
/// Returns the seeded `run_id`s. Sequential v1 — see [`BackfillRequest`].
pub async fn backfill_schedule(
    db: &DatabaseConnection,
    workspace_id: uuid::Uuid,
    workspace: &dyn crate::WorkflowWorkspaceContext,
    schedule_id: &str,
    request: BackfillRequest,
) -> Result<BackfillResult, ScheduleError> {
    let s = get_schedule(db, workspace_id, schedule_id).await?;
    if request.to <= request.from {
        return Err(ScheduleError::Invalid(
            "backfill `to` must be after `from`".into(),
        ));
    }

    // Cron-replay seeds every occurrence at once, which is a request for N
    // concurrent runs of one pipeline — exactly what single-flight forbids, and
    // for the same reason chunked backfill is now pinned to one chunk at a time:
    // every run of a pipeline shares one `<schema>_raw.<table>` staging buffer, and a
    // fold's watermark spans the whole buffer, so concurrent runs consume each
    // other's half-loaded rows.
    //
    // Rejected up front rather than seeded-then-collapsed. Previously
    // occurrence #1 took the lease, #2 returned `AlreadyRunning`, the loop
    // stopped at the first error, and the caller got one run plus a success
    // response claiming N planned — the worst of the options. `oxyc airway
    // backfill` (the chunked backfill route) is the tool for this: it splits a window into checkpointed
    // chunks and runs them serially, resuming where it left off.
    if s.target_kind == "airway" {
        return Err(ScheduleError::Invalid(
            "cron-replay backfill is not supported for airway schedules: it would \
             start several runs of one pipeline at once, which corrupts the shared \
             staging buffer. Use `oxyc airway backfill --from … --to …` (or the \
             Backfill dialog), which runs checkpointed chunks one at a time and \
             resumes on failure. To re-fire a SINGLE missed slot, use Run now — \
             that seeds one run, which single-flight admits."
                .into(),
        ));
    }

    // System-managed kinds: the schedule row exists so the cadence is
    // configurable, but the work behind it has no per-occurrence identity to
    // replay. A monitor scan reads whatever the warehouse holds now; a health
    // evaluation and a pre-aggregation cycle refresh a cache to *current*.
    // Seeding "the run that would have happened at 03:00" is meaningless for
    // all three — it would just run the same present-tense job N times.
    // Rejected up front, with the reason, rather than reaching
    // `seed_backfill_occurrence` and failing there as an unknown kind (a 500
    // that reads like a bug). `Run now` is the operation these kinds do have.
    // An app pipeline replays history through its own backfill route, which
    // walks windows of the cursor, never cron occurrences (pipelines design
    // §5.3); its rows are not the tenant's either.
    if s.target_kind == "pipeline" {
        return Err(ScheduleError::Invalid(
            "backfill is not supported for pipeline schedules: a pipeline replays history \
             through its own backfill, by cursor window"
                .into(),
        ));
    }
    if matches!(
        s.target_kind.as_str(),
        "monitor_scan" | "health_eval" | "preagg_cycle"
    ) {
        return Err(ScheduleError::Invalid(format!(
            "backfill is not supported for {} schedules: the job refreshes to the \
             present, so replaying a past occurrence would re-run the same work \
             under a misleading logical date. Use Run now instead.",
            s.target_kind
        )));
    }

    // The cron evaluator's range is half-open (after, until], so step
    // back one second on the lower bound so the very first occurrence at
    // `from` is included — operators expect the inclusive range they typed
    // in the dialog.
    let after = request.from - chrono::Duration::seconds(1);
    let occurrences = occurrences_between(
        &s.cron_expr,
        &s.timezone,
        after,
        request.to,
        BACKFILL_MAX_OCCURRENCES,
    )
    .map_err(ScheduleError::Invalid)?;

    let planned = occurrences.len();
    if planned == 0 {
        return Ok(BackfillResult {
            run_ids: Vec::new(),
            planned: 0,
        });
    }

    let mut run_ids = Vec::with_capacity(planned);
    for occurrence in occurrences {
        let run_id =
            match seed_backfill_occurrence(db, workspace, &s, occurrence, &request.concurrency)
                .await
            {
                Ok(id) => id,
                Err(e) => {
                    tracing::warn!(
                        target: "scheduler",
                        schedule_id = %s.id,
                        logical_date = %occurrence,
                        error = %e,
                        "backfill: seed failed; stopping at first error",
                    );
                    if run_ids.is_empty() {
                        return Err(ScheduleError::Invalid(e));
                    }
                    // Partial success: return what we have so the operator
                    // can act on it rather than losing the seeded runs.
                    return Ok(BackfillResult { run_ids, planned });
                }
            };
        run_ids.push(run_id);
    }

    Ok(BackfillResult { run_ids, planned })
}

async fn seed_backfill_occurrence(
    db: &DatabaseConnection,
    workspace: &dyn crate::WorkflowWorkspaceContext,
    s: &schedule::Model,
    occurrence: chrono::DateTime<chrono::Utc>,
    _concurrency: &Option<String>,
) -> Result<String, String> {
    match s.target_kind.as_str() {
        "workflow" => {
            let req = StartAutomationRequest {
                workflow_ref: s.target_ref.clone(),
                variables: s.variables.clone(),
                retry_from_run_id: None,
                cache_enabled: false,
                invalidate_steps: None,
                invalidate_iterations: None,
                thread_id: None,
                schedule_id: Some(s.id.clone()),
                trigger: Some("backfill".to_string()),
                logical_date: Some(occurrence),
                retry_of: None,
            };
            start_automation_run(
                db,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            .map_err(|e| e.to_string())
        }
        "airway" => {
            let req = StartAirwayRequest {
                pipeline_ref: s.target_ref.clone(),
                variables: s.variables.clone(),
                thread_id: None,
                resources: Vec::new(),
                schedule_id: Some(s.id.clone()),
                trigger: Some("backfill".to_string()),
                logical_date: Some(occurrence),
                retry_of: None,
                // Schedule "backfill" is cron-replay, not a date-window
                // backfill — it re-fires occurrences, it doesn't pin a window.
                backfill_from: None,
                backfill_to: None,
            };
            start_airway_run(
                db,
                workspace,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            .map_err(|e| e.to_string())
        }
        "agent" => {
            let question = s.question.clone().ok_or_else(|| {
                "agent schedule has no question stored — re-save the schedule".to_string()
            })?;
            let req = StartAgentRequest {
                agent_id: s.target_ref.clone(),
                question,
                thread_id: None,
                schedule_id: Some(s.id.clone()),
                trigger: Some("backfill".to_string()),
                logical_date: Some(occurrence),
                retry_of: None,
            };
            start_agent_run(
                db,
                req,
                agentic_core::airconductor::TaskScope::Global,
                s.workspace_id,
            )
            .await
            .map_err(|e| e.to_string())
        }
        // `backfill_schedule` rejects the system-managed kinds
        // (`monitor_scan`, `health_eval`, `preagg_cycle`) before it gets here,
        // so what remains really is unrecognised.
        other => Err(format!("unknown target_kind {other:?}")),
    }
}

#[cfg(test)]
mod interval_tests {
    use super::*;
    use agentic_runtime::entity::schedule;

    fn row(cron: &str) -> schedule::Model {
        let now = chrono::Utc::now().fixed_offset();
        schedule::Model {
            id: "s1".into(),
            workspace_id: uuid::Uuid::nil(),
            project_id: None,
            branch_id: None,
            name: "h".into(),
            target_kind: "health_eval".into(),
            target_ref: uuid::Uuid::nil().to_string(),
            question: None,
            variables: None,
            cron_expr: cron.into(),
            timezone: "UTC".into(),
            enabled: true,
            next_run_at: now,
            last_fired_at: None,
            last_run_id: None,
            last_error: None,
            missed_runs: 0,
            last_missed_at: None,
            created_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn cron_string_for_interval() {
        assert_eq!(
            health_interval_cron(std::time::Duration::from_secs(1800)),
            "@interval:1800"
        );
    }

    #[test]
    fn next_run_for_interval_is_now_plus_interval() {
        let now = chrono::Utc::now();
        let next = next_run_for(&row("@interval:1800"), now).unwrap();
        assert_eq!((next.to_utc() - now).num_seconds(), 1800);
    }

    #[test]
    fn next_run_for_plain_cron_uses_cron_engine() {
        // "*/10 * * * *" — next fire is within 10 minutes, never +1800s arithmetic.
        let now = chrono::Utc::now();
        let next = next_run_for(&row("*/10 * * * *"), now).unwrap();
        assert!((next.to_utc() - now).num_seconds() <= 600);
    }

    #[test]
    fn malformed_interval_is_error() {
        assert!(next_run_for(&row("@interval:nope"), chrono::Utc::now()).is_err());
    }
}
