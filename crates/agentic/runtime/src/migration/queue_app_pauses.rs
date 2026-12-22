//! An operator's pause of a whole app's functions, or of a whole org's, holds
//! their queued runs: the pause scopes `app_functions_paused` and
//! `org_functions_paused` (`internal-docs/2026-12-21-app-task-groups-design.md`
//! §3.2, "The app and org pauses").
//!
//! - **`app_functions_paused`**: the app's own switch (`apps.functions_paused`
//!   and its `"*"` note), mirrored by the console write that sets it
//!   (`agentic_runtime::function_hold::sync`). Target `<app_id>`.
//! - **`org_functions_paused`**: the org's kill switch, the
//!   `pause_app_functions` flag, mirrored as one row per app of a stopped org by
//!   the reconcile every serve process runs. Target `<app_id>` too, so the
//!   probe stays an equality on `UNIQUE (scope, target)` and the queue never
//!   learns which org an app is in.
//!
//! Both match a run through its `app_scope`'s app id, every environment, as
//! admission refuses them. No column, no index. The CHECK is replaced, not
//! edited (see `AddQueueAppHolds`).
//!
//! **Revert-safe**: the previous build has no arm for these scopes, so its
//! selections claim the runs and admission refuses them, as before this build.
//! Its forgotten-pause gauge counts the rows as operator pauses (it leaves out
//! only `app`, `app_function` and `app_function_schedule`), and its Internal
//! jobs lists them among the queue pauses, where Resume deletes one. `down`
//! removes the mirrored rows before it narrows the CHECK, so it cannot fail on
//! them.

use sea_orm_migration::prelude::*;

pub struct AddQueueAppPauses;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueAppPauses {
    fn name(&self) -> &str {
        "m20261222_000001_add_queue_app_pauses"
    }
}

/// The name Postgres gave the inline CHECK of `AddQueueOperatorTables`, which
/// `AddQueueAppHolds` and `AddQueueFunctionPauses` replaced under the same name.
const SCOPE_CHECK: &str = "agentic_queue_pauses_scope_check";

const BEFORE: &str = "'all', 'source_type', 'workspace', 'app', 'app_function', \
                      'app_function_schedule'";

#[async_trait::async_trait]
impl MigrationTrait for AddQueueAppPauses {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ({BEFORE}, 'app_functions_paused', 'org_functions_paused'))"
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
             WHERE scope IN ('app_functions_paused', 'org_functions_paused')"
                .to_string(),
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ({BEFORE}))"
            ),
        ] {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }
}
