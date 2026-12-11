//! The preview queue's one step: start the oldest queued run of a workspace
//! when none is running, and seed what it runs (see `previews::runs` for the
//! whole cycle). Rows only — the run itself is driven on the worker fleet.
//!
//! Below the line the previews lift draws: the custom-app automation run's
//! preview mode registers its run through [`register_environment_run`],
//! starts it through [`advance`], checks a cancel against
//! [`procedure_run_branch`] and ends a closed request's queued run through
//! [`end_queued_of_closed_polls`], from `oxy-api-custom-apps-agent` by way of
//! the port that surface owns (`oxy-server` implements it over these).

mod automation_seed;

use agentic_core::run_queue::RunQueue;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait,
    Statement, TransactionTrait,
};
use serde_json::Value;
use uuid::Uuid;

/// The flag. Truthy (`1`/`true`/`yes`/`on`) turns preview runs on.
pub const RUNS_FLAG_ENV: &str = "OXY_PREVIEW_RUNS";

pub fn runs_enabled() -> bool {
    std::env::var(RUNS_FLAG_ENV).is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
}

/// A custom-app environment's preview automation run, as its request
/// registers it: queued, `kind = 'procedure'`, its key derived from `branch`.
pub struct NewEnvironmentRun<'a> {
    pub run_id: Uuid,
    pub workspace_id: Uuid,
    /// `app-env/<app_id>/<environment>`.
    pub branch: &'a str,
    pub revision_id: Uuid,
    /// The automation's file path in `revision_id`.
    pub target_ref: &'a str,
    /// The run's variables and the app environment that asked.
    pub options: Value,
    pub requested_by: Uuid,
}

/// Queue `run` in the caller's transaction, beside the poll row the bundle
/// reads, so both are written or neither is. [`advance`] starts it.
pub async fn register_environment_run(
    txn: &DatabaseTransaction,
    run: NewEnvironmentRun<'_>,
) -> Result<(), DbErr> {
    txn.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "INSERT INTO workspace_preview_runs \
             (run_id, workspace_id, branch, preview_key, revision_id, kind, target_ref, \
              options, state, requested_by) \
         VALUES ($1, $2, $3, $4, $5, 'procedure', $6, $7, 'queued', $8)",
        [
            run.run_id.to_string().into(),
            run.workspace_id.into(),
            run.branch.to_string().into(),
            crate::namespace::preview_key(run.workspace_id, run.branch).into(),
            run.revision_id.into(),
            run.target_ref.into(),
            run.options.into(),
            run.requested_by.into(),
        ],
    ))
    .await?;
    Ok(())
}

/// The branch of the preview automation run `run_id`: `None` when there is no
/// such run, or it is not a `procedure` run.
pub async fn procedure_run_branch(
    db: &DatabaseConnection,
    run_id: Uuid,
) -> Result<Option<String>, DbErr> {
    let row = entity::workspace_preview_runs::Entity::find_by_id(run_id.to_string())
        .one(db)
        .await?;
    Ok(row
        .filter(|row| row.kind == "procedure")
        .map(|row| row.branch))
}

/// End the queued preview run of every custom-app automation poll row that is
/// closed `failed` or `cancelled` (`only`: just that run), so a request the
/// bundle was told ended does not start later.
pub async fn end_queued_of_closed_polls(
    db: &DatabaseConnection,
    only: Option<Uuid>,
) -> Result<(), DbErr> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE workspace_preview_runs p SET state = 'finished', finished_at = now() \
         FROM customer_app_automation_runs a \
         WHERE a.id::text = p.run_id AND p.state = 'queued' AND p.kind = 'procedure' \
           AND a.status IN ('failed', 'cancelled') \
           AND ($1::text IS NULL OR p.run_id = $1)",
        [only.map(|id| id.to_string()).into()],
    ))
    .await?;
    Ok(())
}

/// The P3 queue step: the oldest queued run of the workspace — a procedure
/// or Airway sample staff started, or a transform build a change check queued
/// — becomes `running` when nothing preview-owned is running there.
const ADVANCE_SQL: &str = "\
    UPDATE workspace_preview_runs SET state = 'running', started_at = now() \
    WHERE run_id = ( \
      SELECT q.run_id FROM workspace_preview_runs q \
      WHERE q.workspace_id = $1 AND q.state = 'queued' \
        AND q.kind IN ('procedure','transform_build','airway_sample') \
        AND NOT EXISTS (SELECT 1 FROM workspace_preview_runs r \
                        WHERE r.workspace_id = q.workspace_id AND r.state = 'running' \
                          AND r.kind IN ('procedure','transform_build','airway_sample')) \
      ORDER BY q.created_at LIMIT 1 FOR UPDATE SKIP LOCKED) \
    RETURNING run_id, kind, branch, preview_key, target_ref, options";

/// Start the next queued run of `workspace_id`, if the workspace has none
/// running: mark it `running` and seed its run, in one transaction. `Some` is
/// the run started. Losing the race to another caller is `Ok(None)` — the
/// `one_running` index refused the second `running` row.
pub async fn advance(
    db: &DatabaseConnection,
    queue: &dyn RunQueue<DatabaseTransaction>,
    workspace_id: Uuid,
) -> Result<Option<String>, DbErr> {
    let txn = db.begin().await?;
    let won = match txn
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            ADVANCE_SQL,
            [workspace_id.into()],
        ))
        .await
    {
        Ok(row) => row,
        Err(e) if is_unique_violation(&e) => {
            txn.rollback().await?;
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let Some(row) = won else {
        txn.rollback().await?;
        return Ok(None);
    };
    let (run_id, kind, key): (String, String, String) = (
        row.try_get("", "run_id")?,
        row.try_get("", "kind")?,
        row.try_get("", "preview_key")?,
    );
    if let Err(e) = seed_started(&txn, queue, workspace_id, &row).await {
        txn.rollback().await?;
        return Err(DbErr::Custom(format!("seeding preview run {run_id}: {e}")));
    }
    // Run start: the key's schemas outlive the run, and a drop claimed but
    // not yet run lets them go (`registry::touch_key`); what the preview
    // already holds is noted on the run, for a build's compare.
    crate::registry::touch_key(&txn, workspace_id, &key, crate::registry::schema_ttl()).await?;
    super::lifecycle::note_held_before(&txn, &run_id, workspace_id, &key).await?;
    txn.commit().await?;
    tracing::info!(target: "preview", %workspace_id, %run_id, %kind, "preview run started");
    Ok(Some(run_id))
}

/// The started run's `agentic_runs` row and root task, by kind: an Airway
/// sample (`super::sample_seed::seed`) or an automation (a procedure or a
/// transform build).
async fn seed_started(
    txn: &sea_orm::DatabaseTransaction,
    queue: &dyn RunQueue<DatabaseTransaction>,
    workspace_id: Uuid,
    row: &sea_orm::QueryResult,
) -> Result<(), String> {
    let get = |col: &str| row.try_get::<String>("", col).map_err(|e| e.to_string());
    let (run_id, kind, branch, key) = (
        get("run_id")?,
        get("kind")?,
        get("branch")?,
        get("preview_key")?,
    );
    let options: Value = row.try_get("", "options").map_err(|e| e.to_string())?;
    let target_ref: Option<String> = row.try_get("", "target_ref").map_err(|e| e.to_string())?;
    let target = target_ref.as_deref().unwrap_or_default();
    if kind == super::sample_seed::RUN_KIND {
        let sample = super::sample_seed::SampleSeed {
            run_id: &run_id,
            workspace_id,
            branch: &branch,
            preview_key: &key,
            target_ref: target,
            options: &options,
        };
        return super::sample_seed::seed(txn, queue, &sample)
            .await
            .map_err(|e| e.to_string());
    }
    let seed = automation_seed::PreviewAutomationSeed {
        run_id: &run_id,
        target_ref: target,
        variables: options.get("variables").filter(|v| !v.is_null()).cloned(),
        workspace_id,
        preview_key: &key,
        branch: &branch,
    };
    automation_seed::seed_preview_automation_run(txn, queue, seed)
        .await
        .map_err(|e| e.to_string())
}

fn is_unique_violation(e: &DbErr) -> bool {
    matches!(
        e.sql_err(),
        Some(sea_orm::SqlErr::UniqueConstraintViolation(_))
    )
}
