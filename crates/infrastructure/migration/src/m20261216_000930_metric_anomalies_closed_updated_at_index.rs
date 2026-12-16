use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

/// The index the anomaly retention sweep (`oxy_metric_monitoring::retention`)
/// walks by: `metric_anomalies (updated_at, id) WHERE status <> 'new'`.
///
/// The sweep reads closed buckets untouched since the window's cutoff, in
/// `(updated_at, id)` order (a keyset cursor), a batch at a time. Partial on
/// the closed statuses, the ones it may delete, so a pass with nothing to do
/// reads a short range of an index rather than the table, and the `new` rows
/// the inbox's New tab is made of cost the index nothing.
///
/// **Concurrently, outside a transaction**, as
/// `m20261216_000720_notification_retention_indexes` does: a scan upserts and
/// a status write updates this table, and a plain `CREATE INDEX` would block
/// both for the length of the build. A failed concurrent build leaves an
/// `INVALID` index that `IF NOT EXISTS` would skip forever, so a leftover one
/// is dropped first. Each `CONCURRENTLY` statement goes through
/// `oxy_migration_tolerance::concurrently::execute`, which keeps the migration
/// session's `lock_timeout` from cancelling it.
///
/// **Rollback-safe**: an index the previous deploy ignores. The sweep does not
/// depend on it for correctness, only for cost.
#[derive(DeriveMigrationName)]
pub struct Migration;

const INDEX: &str = "idx_metric_anomalies_closed_updated_at";

async fn drop_if_invalid(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let db = manager.get_connection();
    let invalid = db
        .query_one_raw(Statement::from_string(
            manager.get_database_backend(),
            format!(
                "SELECT 1 FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid \
                 WHERE c.relname = '{INDEX}' AND pg_table_is_visible(c.oid) \
                   AND NOT i.indisvalid"
            ),
        ))
        .await?;
    if invalid.is_some() {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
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
        drop_if_invalid(manager).await?;
        concurrently::execute(
            manager,
            &format!(
                "CREATE INDEX CONCURRENTLY IF NOT EXISTS {INDEX} \
                 ON metric_anomalies (updated_at, id) WHERE status <> 'new'"
            ),
        )
        .await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        concurrently::execute(
            manager,
            &format!("DROP INDEX CONCURRENTLY IF EXISTS {INDEX}"),
        )
        .await
    }
}
