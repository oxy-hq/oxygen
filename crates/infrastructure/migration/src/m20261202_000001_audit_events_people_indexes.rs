use oxy_migration_tolerance::concurrently;
use sea_orm_migration::prelude::*;
use sea_orm_migration::sea_orm::{ConnectionTrait, Statement};

/// The two indexes behind the staff audit log's default view and its date range
/// (`oxy_surface_core::audit::search_events`, 2026-12-02), built without locking
/// `audit_events`.
///
/// - `idx_audit_events_people_seq`: rows a person or a credential wrote, newest first.
///   The console now hides the platform's own writes by default (`actor_type <>
///   'system'`), and an app writes one a minute, so without it a page of people's
///   actions walks the whole `seq` index past every system row first. Partial, so
///   the per-minute system writes cost it nothing.
/// - `idx_audit_events_created_at`: `?since=` / `?until=` seek to the window instead
///   of reading every newer row.
///
/// **Concurrently, outside a transaction**, for the reason
/// `m20261005_000001_audit_events_token_indexes` gives: `audit_events` takes a row
/// per audited request, so a plain `CREATE INDEX` would stall them for the build.
/// One statement per call, and a failed concurrent build's `INVALID` leftover is
/// dropped first, as there.
///
/// Index DDL is not a row change: the append-only trigger and the per-org hash
/// chain are untouched. **Rollback-safe**: indexes the previous deploy ignores.
#[derive(DeriveMigrationName)]
pub struct Migration;

/// Each index's name, and what follows `ON`.
const INDEXES: &[(&str, &str)] = &[
    (
        "idx_audit_events_people_seq",
        "audit_events (seq DESC) WHERE actor_type <> 'system'",
    ),
    (
        "idx_audit_events_created_at",
        "audit_events (created_at DESC)",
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
        for (index, _) in INDEXES.iter().rev() {
            concurrently::execute(
                manager,
                &format!("DROP INDEX CONCURRENTLY IF EXISTS {index}"),
            )
            .await?;
        }
        Ok(())
    }
}
