use sea_orm_migration::prelude::*;

/// Drops `stripe_webhook_events`, the Stripe webhook ledger
/// `m20260424_000002_create_stripe_webhook_events` created.
///
/// Its only writer was the Stripe webhook (`POST /api/webhooks/stripe` and
/// billing's `webhook_apply`), and nothing ever read it but that writer. Both went,
/// with the entity module, when billing was removed (#4718, `6d72bb728`,
/// 2026-12-01; `internal-docs/legacy-removal.md`, "Billing"). Since then nothing in
/// the tree selects from, writes to or joins it, so it does not grow and has
/// nothing to sweep.
///
/// **Rollback-safe**: release 0.5.163 is the first that carries that removal, and
/// neither it nor any later binary names the table, so running the previous deploy
/// against a schema without it is fine. Rows are not kept: `down` recreates the
/// empty table and its index.
///
/// `org_billing` is not dropped here: two readers still select from it
/// (`legacy-removal.md`).
#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = "DROP TABLE IF EXISTS stripe_webhook_events;";

/// The schema `m20260424_000002_create_stripe_webhook_events` left (the table comes
/// back empty).
const DOWN_SQL: &str = "\
CREATE TABLE IF NOT EXISTS stripe_webhook_events (
    stripe_event_id varchar NOT NULL PRIMARY KEY,
    event_type varchar NOT NULL,
    payload jsonb NOT NULL,
    processed_at timestamp with time zone NOT NULL DEFAULT CURRENT_TIMESTAMP,
    status varchar NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    last_error text NULL
);
CREATE INDEX IF NOT EXISTS idx_stripe_webhook_events_type
    ON stripe_webhook_events (event_type, processed_at);
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(UP_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(DOWN_SQL)
            .await?;
        Ok(())
    }
}
