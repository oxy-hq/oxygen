use sea_orm_migration::prelude::*;

/// Deletes the `org_team_members` rows whose person is no longer a member of
/// the team's org.
///
/// Removing someone from an org used to leave their team rows behind, and
/// inviting them back restored every team grant they had. Removal now deletes
/// them in its own transaction (`oxy_tenancy::removal`); this clears the ones
/// already left over. A team row is only meaningful for an org member (a
/// frontline worker is never in a team), so every row this deletes was inert.
///
/// Deliberately NOT done for `app_members`: a frontline worker's grant is an
/// `app_members` row with no `org_members` row, so an orphan there cannot be
/// told from a crew grant by this table alone.
///
/// **Rollback-safe**: only dead rows go, and the previous binary reads teams
/// only through org membership. **Idempotent**: a second run finds nothing.
/// `down` cannot bring rows back and does nothing.
#[derive(DeriveMigrationName)]
pub struct Migration;

pub const BACKFILL_SQL: &str = "\
DELETE FROM org_team_members m
USING org_teams t
WHERE t.id = m.team_id
  AND NOT EXISTS (
      SELECT 1 FROM org_members o
      WHERE o.org_id = t.org_id AND o.user_id = m.user_id
  );
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared(BACKFILL_SQL)
            .await?;
        Ok(())
    }

    async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
