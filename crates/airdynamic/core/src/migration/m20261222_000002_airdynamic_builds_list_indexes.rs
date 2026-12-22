//! The two indexes the builds list reads by.
//!
//! - `airdynamic_builds_world_created` serves `GET …/worlds/{world}/builds`: one world's
//!   builds, newest first.
//! - `airdynamic_environments_build` serves that list's join from a build to the
//!   environments pointing at it (the primary key leads with `workspace_id`).
//!
//! **Concurrently, outside a transaction**, as
//! `m20261213_000001_function_invocation_created_at_index` does: both tables already hold
//! rows and take writes, so a plain `CREATE INDEX` would block them for the length of the
//! build. A failed concurrent build leaves an `INVALID` index that `IF NOT EXISTS` would
//! skip forever, so a leftover one is dropped first. Each `CONCURRENTLY` statement goes
//! through `oxy_migration_tolerance::concurrently::execute`, which keeps the migration
//! session's `lock_timeout` from cancelling the build.
//!
//! **Rollback-safe**: indexes the previous binary ignores; they change no query's answer.

use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

#[derive(DeriveMigrationName)]
pub struct Migration;

/// `(index, table, columns)`.
const INDEXES: [(&str, &str, &str); 2] = [
    (
        "airdynamic_builds_world_created",
        "airdynamic_builds",
        "workspace_id, world, created_at DESC, id DESC",
    ),
    (
        "airdynamic_environments_build",
        "airdynamic_environments",
        "build_id",
    ),
];

async fn drop_if_invalid(manager: &SchemaManager<'_>, index: &str) -> Result<(), DbErr> {
    let invalid = manager
        .get_connection()
        .query_one_raw(Statement::from_string(
            manager.get_database_backend(),
            format!(
                "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                 WHERE c.relname = '{index}' AND pg_table_is_visible(c.oid) \
                   AND NOT i.indisvalid"
            ),
        ))
        .await?;
    if invalid.is_some() {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
        )
        .await?;
    }
    Ok(())
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (index, table, columns) in INDEXES {
            drop_if_invalid(manager, index).await?;
            concurrently::execute(
                manager,
                &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {index} ON {table} ({columns})"),
            )
            .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (index, _, _) in INDEXES.iter().rev() {
            concurrently::execute(
                manager,
                &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
            )
            .await?;
        }
        Ok(())
    }
}
