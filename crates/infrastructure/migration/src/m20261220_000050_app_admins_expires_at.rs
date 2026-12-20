//! A platform grant can carry an end date (`app_admins.expires_at`).
//!
//! NULL, the default, is a grant that never ends, which is every row today. A
//! non-NULL time at or before now makes the grant read as no standing at all
//! (`oxy_access::globals`), while the row stays as evidence of who held it.
//!
//! One nullable column on a control-plane table, so a revert is safe: the
//! previous binary ignores it and honours the grant again.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "ALTER TABLE app_admins ADD COLUMN IF NOT EXISTS expires_at TIMESTAMPTZ NULL",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("ALTER TABLE app_admins DROP COLUMN IF EXISTS expires_at")
            .await?;
        Ok(())
    }
}
