//! An app's hold of its own queued work: the pause scope `app`, and the run
//! column it matches (`internal-docs/2026-12-21-app-task-groups-design.md`
//! §3.2, PR 2a).
//!
//! - **`agentic_runs.app_scope`**: `<app_id>/<environment>` (`production`
//!   when the run names none) on every root run of an app function, written
//!   by the two places that insert one (`app_function_queue`'s seed and the
//!   cron `fire`). NULL on every other run, and on an app function's run
//!   queued before this build. Nullable, no default and no backfill, so the
//!   `ADD COLUMN` is a catalog change. `IF NOT EXISTS`: the concurrency-groups
//!   change (§3.1, PR 1a) adds the same column, and whichever of the two runs
//!   second does nothing.
//! - **`agentic_queue_pauses` scope `app`**: the target is an `app_scope`.
//!   The CHECK is replaced, not edited: Postgres has no `ALTER CONSTRAINT` for
//!   a CHECK's expression. The pauses table holds a handful of rows, so the
//!   new constraint's validation reads nothing to speak of.
//!
//! No index on `app_scope`: the selections reach it through a run they have
//! already found, and the hold's probe is the pauses table's
//! `UNIQUE (scope, target)`.
//!
//! **The reader ships first.** A build before this one does not know scope
//! `app`, so it would drive a held run. This build writes the column and
//! reads the scope; the build that lets an app write a hold comes after it
//! is deployed everywhere.
//!
//! **Revert-safe**: the previous build reads neither. `down` removes app holds
//! before it narrows the CHECK, so it cannot fail on them, and it keeps the
//! column, which PR 1a may own by then.

use sea_orm_migration::prelude::*;

pub struct AddQueueAppHolds;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueAppHolds {
    fn name(&self) -> &str {
        "m20261221_000002_add_queue_app_holds"
    }
}

/// The name Postgres gave the inline CHECK of `AddQueueOperatorTables`
/// (`<table>_<column>_check`), kept for the replacement.
const SCOPE_CHECK: &str = "agentic_queue_pauses_scope_check";

#[async_trait::async_trait]
impl MigrationTrait for AddQueueAppHolds {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "ALTER TABLE agentic_runs ADD COLUMN IF NOT EXISTS app_scope TEXT".to_string(),
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ('all', 'source_type', 'workspace', 'app'))"
            ),
        ] {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        for sql in [
            "DELETE FROM agentic_queue_pauses WHERE scope = 'app'".to_string(),
            format!("ALTER TABLE agentic_queue_pauses DROP CONSTRAINT IF EXISTS {SCOPE_CHECK}"),
            format!(
                "ALTER TABLE agentic_queue_pauses ADD CONSTRAINT {SCOPE_CHECK} \
                 CHECK (scope IN ('all', 'source_type', 'workspace'))"
            ),
        ] {
            db.execute_unprepared(&sql).await?;
        }
        Ok(())
    }
}
