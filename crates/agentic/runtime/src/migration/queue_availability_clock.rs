//! `agentic_queue_clock`: when the database last came back from an outage.
//!
//! One row, written only by a process that has just seen an outage end
//! (`oxy_airconductor::crud::availability::mark_recovered`), and read by the
//! reaper and the run-lease check: both count a claim's silence from that
//! moment, so a claim has its whole visibility timeout again after an
//! outage. Without it, a failover longer than the visibility timeout had
//! every in-flight task requeued or dead-lettered under a worker that was
//! still running it. The reasoning, and what it costs, is that module's.
//!
//! Seeded at the epoch, which reads as "no outage on record": a database
//! that never fails reaps exactly as it did before this table.
//!
//! **Revert-safe**: the previous build reads and writes none of it, and
//! reaps as it always did.

use sea_orm_migration::prelude::*;

pub struct AddQueueAvailabilityClock;

/// Named by hand: `DeriveMigrationName` takes the module path (see
/// `AddCompileTaskBackoffIndex`).
impl MigrationName for AddQueueAvailabilityClock {
    fn name(&self) -> &str {
        "m20261219_000004_add_queue_availability_clock"
    }
}

/// `id` is a constant the primary key holds to one row.
const CLOCK_TABLE_SQL: &str = "CREATE TABLE IF NOT EXISTS agentic_queue_clock ( \
        id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id), \
        available_since TIMESTAMPTZ NOT NULL \
    )";

const CLOCK_SEED_SQL: &str = "INSERT INTO agentic_queue_clock (id, available_since) \
     VALUES (TRUE, 'epoch'::timestamptz) ON CONFLICT (id) DO NOTHING";

#[async_trait::async_trait]
impl MigrationTrait for AddQueueAvailabilityClock {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let db = manager.get_connection();
        db.execute_unprepared(CLOCK_TABLE_SQL).await?;
        db.execute_unprepared(CLOCK_SEED_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("DROP TABLE IF EXISTS agentic_queue_clock")
            .await?;
        Ok(())
    }
}
