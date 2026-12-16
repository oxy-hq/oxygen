use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

/// The indexes the inbox retention sweep (`oxy_api_notifications::inbox_retention`)
/// reads by, so neither a batch nor a pass with nothing to do reads a table:
///
/// - `notification_sends (created_at, id)`: the sweep walks expired sends in
///   that order, a keyset cursor, a batch at a time.
/// - `notifications (message_id)`: it deletes a send's inbox rows by their
///   send. The delivery task finds a send's rows the same way
///   (`delivery::deliver_send`), and until now read the table to do it.
/// - `notifications (created_at, id)`: the pass's last step, inbox rows past
///   the window that no send leads to (rows from before sends existed, and an
///   app's rows whose send went with the app), walked in that order.
///
/// **Concurrently, outside a transaction**, as
/// `m20261213_000003_notification_delivery_attempted_at_index` does and for its
/// reason: both tables take a row per notification sent, so a plain
/// `CREATE INDEX` would block every send for the length of the build. A failed
/// concurrent build leaves an `INVALID` index that `IF NOT EXISTS` would skip
/// forever, so a leftover one is dropped first. Each `CONCURRENTLY` statement
/// goes through `oxy_migration_tolerance::concurrently::execute`, which keeps
/// the migration session's `lock_timeout` from cancelling it.
///
/// **Rollback-safe**: indexes the previous deploy ignores. The sweep does not
/// depend on them for correctness, only for cost.
#[derive(DeriveMigrationName)]
pub struct Migration;

const INDEXES: [(&str, &str); 3] = [
    (
        "idx_notification_sends_created_at",
        "notification_sends (created_at, id)",
    ),
    ("idx_notifications_message_id", "notifications (message_id)"),
    (
        "idx_notifications_created_at",
        "notifications (created_at, id)",
    ),
];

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
        for (index, on) in INDEXES {
            drop_if_invalid(manager, index).await?;
            concurrently::execute(
                manager,
                &format!("CREATE INDEX CONCURRENTLY IF NOT EXISTS {index} ON {on}"),
            )
            .await?;
        }
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        for (index, _) in INDEXES {
            concurrently::execute(
                manager,
                &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
            )
            .await?;
        }
        Ok(())
    }
}
