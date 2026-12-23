//! `app_mail_deletions`: the apps whose inbound mail is still to be removed
//! from the object store.
//!
//! An app row goes in four ways: its own delete, and the cascades of a
//! workspace, an org deleted by its owner and an org deleted by staff. Only the
//! first removed anything from storage. A trigger records every one of them in
//! the deleting transaction, so a rolled-back delete records nothing and a new
//! delete path cannot forget to. The storage sweeper reads the rows
//! (`oxy_custom_apps::storage::mail_deletions`).
//!
//! Holds an app id and a time, nothing of the mail. Expand-only: a binary from
//! before this migration deletes apps as it did.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS app_mail_deletions (
    app_id UUID PRIMARY KEY,
    deleted_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE OR REPLACE FUNCTION record_app_mail_deletion() RETURNS trigger AS $$
BEGIN
    INSERT INTO app_mail_deletions (app_id) VALUES (OLD.id) ON CONFLICT DO NOTHING;
    RETURN NULL;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS apps_record_mail_deletion ON apps;
CREATE TRIGGER apps_record_mail_deletion AFTER DELETE ON apps
    FOR EACH ROW EXECUTE FUNCTION record_app_mail_deletion();
"#;

const DOWN_SQL: &str = r#"
DROP TRIGGER IF EXISTS apps_record_mail_deletion ON apps;
DROP FUNCTION IF EXISTS record_app_mail_deletion();
DROP TABLE IF EXISTS app_mail_deletions;
"#;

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
