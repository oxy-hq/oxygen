//! OLTP change stream relay, platform side: `oltp_change_relays.min_interval_secs`,
//! the least time staff want between an org's relay passes. The sweep paces
//! a mark's passes to it, so an org that asked for a coarse cadence ships
//! fewer, larger Airhouse commits. `NULL` keeps the relay's own redrain
//! interval, which is every mark's behaviour before this column.
//!
//! The column has no `CHECK`: a constraint restricts what a binary one
//! release back may write, so the rollback gate counts it as a removal. The
//! staff route that sets it refuses a value outside 0 to a day
//! (`marks::MAX_INTERVAL_SECS`), and the relay reads a negative one as none.
//!
//! Additive and revert-safe: a nullable column a binary one release back
//! never reads.

use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const UP_SQL: &str =
    "ALTER TABLE oltp_change_relays ADD COLUMN IF NOT EXISTS min_interval_secs INTEGER";

const DOWN_SQL: &str = "ALTER TABLE oltp_change_relays DROP COLUMN IF EXISTS min_interval_secs";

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
