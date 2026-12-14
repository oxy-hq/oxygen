use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

/// An index on `app_function_invocations (created_at)`.
///
/// The invocation retention sweep (`oxy_custom_apps::invocation_retention`)
/// deletes rows older than `OXY_APP_INVOCATION_RETENTION_DAYS` in batches of
/// `created_at < $1 LIMIT n`. Every other index on the table leads with
/// `app_id` or is partial on something else, so without this each batch reads
/// the table until it has found `n` expired rows, and the pass that finds
/// none reads all of it, every six hours. With it, a batch is a range scan
/// from the oldest row and an empty pass is one probe.
///
/// **Concurrently, outside a transaction**, for the reason
/// `m20260911_000002_function_failure_fingerprint_index` gives: the table takes
/// a row per invocation, so a plain `CREATE INDEX` would block every function
/// call for the length of the build. A failed concurrent build leaves an
/// `INVALID` index that `IF NOT EXISTS` would skip forever, so a leftover one
/// is dropped first. Each `CONCURRENTLY` statement goes through
/// `oxy_migration_tolerance::concurrently::execute`: the migration session's
/// `lock_timeout` would otherwise cancel the build while it waits, as it must,
/// for older transactions to end.
///
/// **Rollback-safe**: an index the previous deploy ignores. The sweep does not
/// depend on it for correctness, only for cost.
#[derive(DeriveMigrationName)]
pub struct Migration;

const INDEX: &str = "idx_app_function_invocations_created_at";

async fn drop_if_invalid(manager: &SchemaManager<'_>, index: &str) -> Result<(), DbErr> {
    let db = manager.get_connection();
    let invalid = db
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
        drop_if_invalid(manager, INDEX).await?;
        concurrently::execute(
            manager,
            &format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {INDEX} \
                 ON app_function_invocations (created_at)"
            ),
        )
        .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
        )
        .await?;
        Ok(())
    }
}
