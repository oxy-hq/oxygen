//! The GitHub webhook's record of delivery ids it has acted on
//! (`oxy_api_github::deliveries`), so a redelivered `push` is a no-op.
//!
//! GitHub sends every delivery with an `X-GitHub-Delivery` GUID, and a
//! redelivery (the App's "Redeliver" button, the REST redeliver call) carries
//! the original's. One row per delivery the receiver acted on: the id, the
//! event, and when it arrived. A second insert of the same id conflicts, and
//! that conflict is the no-op. Rows older than the redelivery window
//! (`oxy_api_github::deliveries::RETENTION_DAYS`) are deleted as deliveries
//! arrive, so the table holds about a week of pushes.
//!
//! Control plane: ids and an event name, no repository content
//! (`data_placement.rs`). A new table, so revert-safe by construction: an
//! older binary never names it.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                r#"
            CREATE TABLE IF NOT EXISTS github_webhook_deliveries (
                delivery_id TEXT PRIMARY KEY,
                event       TEXT NOT NULL,
                received_at TIMESTAMPTZ NOT NULL DEFAULT now()
            );
            CREATE INDEX IF NOT EXISTS github_webhook_deliveries_received_at
                ON github_webhook_deliveries (received_at);
            "#,
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS github_webhook_deliveries")
            .await?;
        Ok(())
    }
}
