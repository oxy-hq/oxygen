use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

/// An index on `notification_deliveries (attempted_at)`.
///
/// The delivery retention sweep (`oxy_api_notifications::delivery_retention`)
/// deletes rows older than `OXY_NOTIFICATION_DELIVERY_RETENTION_DAYS` in
/// batches of `attempted_at < $1 LIMIT n`. The table's only index is its
/// primary key, `(notification_id, channel)`, so without this each batch reads
/// the table until it has found `n` expired rows, and the pass that finds none
/// reads all of it, every six hours. With it, a batch is a range scan from the
/// oldest row and an empty pass is one probe.
///
/// **Concurrently, outside a transaction**, as
/// `m20261213_000001_function_invocation_created_at_index` does and for its
/// reason: the table takes a row per delivery attempt, so a plain
/// `CREATE INDEX` would block every notification delivery for the length of
/// the build. A failed concurrent build leaves an `INVALID` index that
/// `IF NOT EXISTS` would skip forever, so a leftover one is dropped first.
/// Each `CONCURRENTLY` statement goes through
/// `oxy_migration_tolerance::concurrently::execute`, which keeps the migration
/// session's `lock_timeout` from cancelling it.
///
/// **Rollback-safe**: an index the previous deploy ignores. The sweep does not
/// depend on it for correctness, only for cost.
#[derive(DeriveMigrationName)]
pub struct Migration;

const INDEX: &str = "idx_notification_deliveries_attempted_at";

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
                 ON notification_deliveries (attempted_at)"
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
