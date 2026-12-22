//! An operator's pause of one app function holds its queued runs: the pause
//! scopes `app_function` and `app_function_schedule`, and the run column they
//! match (`internal-docs/2026-12-21-app-task-groups-design.md` §3.2, "The
//! staff function pause", PR 2c).
//!
//! - **`agentic_runs.app_function_name`**: the function an app function root
//!   run runs, written beside `app_scope` by the two places that insert one
//!   (`app_hold::stamp_app_scope`). Until now it was only inside `name`, and a
//!   cron fire's `name` is its schedule's. NULL on every other run, and on an
//!   app function's run queued before this build. Nullable, no default and no
//!   backfill, so the `ADD COLUMN` is a catalog change; `IF NOT EXISTS`, as
//!   `app_scope` was added.
//! - **`agentic_queue_pauses` scopes `app_function` and
//!   `app_function_schedule`**: target `<app_id>/<function>`, mirrored from
//!   `apps.function_pauses` by the console write that sets the pause
//!   (`agentic_runtime::function_hold`). The CHECK is replaced, not edited
//!   (see `AddQueueAppHolds`).
//!
//! No index: the selections reach the column through a run they have already
//! found, and the pause probe is the pauses table's `UNIQUE (scope, target)`.
//!
//! **Revert-safe**: the previous build reads neither the column nor the new
//! scopes. Its selections match no arm for a function pause's row, so a
//! paused function's queued run is claimed and refused at admission, as
//! before this build. Its forgotten-pause gauge counts the rows as operator
//! pauses (`scope <> 'app'`), and its Internal jobs lists them among the
//! queue pauses, where Resume deletes one. `down` removes the mirrored rows
//! before it narrows the CHECK, so it cannot fail on them, and drops the
//! column, which nothing else writes.

use sea_orm_migration::prelude::*;

pub struct AddQueueFunctionPauses;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueFunctionPauses {
    fn name(&self) -> &str {
        "m20261221_000003_add_queue_function_pauses"
    }
}

/// The name Postgres gave the inline CHECK of `AddQueueOperatorTables`, which
/// `AddQueueAppHolds` replaced under the same name.
const SCOPE_CHECK: &str = "agentic_queue_pauses_scope_check";

#[async_trait::async_trait]
impl MigrationTrait for AddQueueFunctionPauses {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "ALTER TABLE agentic_runs ADD COLUMN IF NOT EXISTS app_function_name TEXT".to_string(),
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ('all', 'source_type', 'workspace', 'app', \
                                  'app_function', 'app_function_schedule'))"
            ),
        ] {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DELETE FROM agentic_queue_pauses \
             WHERE scope IN ('app_function', 'app_function_schedule')"
                .to_string(),
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ('all', 'source_type', 'workspace', 'app'))"
            ),
            "ALTER TABLE agentic_runs DROP COLUMN IF EXISTS app_function_name".to_string(),
        ] {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }
}
