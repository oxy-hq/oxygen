use sea_orm_migration::prelude::*;

/// `notification_notices_told`: the dedupe key of a platform notice whose
/// inbox row the retention sweep deleted.
///
/// A platform notice is sent at most once per (recipient, org, kind, subject),
/// and the send found the earlier `notifications` row to know
/// (`oxy_notifications::platform::send`). The inbox now keeps 30 days
/// (`oxy_api_notifications::inbox_retention`), so the row goes and, without
/// this, a workspace that became ready again, or a webhook delivered a second
/// time, would tell the person again. The sweep moves the key here in the same
/// statement that deletes the row; the send checks both in one statement.
///
/// Ids, kinds and the subject's id only: no text. One row per person per
/// platform notice older than the window, kept while the person and the org
/// exist (both `ON DELETE CASCADE`).
///
/// **Rollback-safe**: a new table the previous deploy never names. A revert
/// loses only what it adds: the previous binary's send does not read it, so a
/// notice whose row was swept could be sent once more after a revert.
#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(
                "CREATE TABLE IF NOT EXISTS notification_notices_told (\
                   user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE, \
                   org_id UUID NOT NULL REFERENCES organizations(id) ON DELETE CASCADE, \
                   kind TEXT NOT NULL, \
                   subject_kind TEXT NOT NULL, \
                   subject_id TEXT NOT NULL, \
                   told_at TIMESTAMPTZ NOT NULL, \
                   PRIMARY KEY (user_id, org_id, kind, subject_kind, subject_id)\
                 )",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS notification_notices_told")
            .await?;
        Ok(())
    }
}
