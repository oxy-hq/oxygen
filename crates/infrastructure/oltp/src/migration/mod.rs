//! SeaORM migrations for the OLTP-owned tables.
//!
//! Uses a **separate tracking table** (`seaql_migrations_oltp`) so this migrator
//! is independent of the central `crates/infrastructure/migration` migrator, mirroring
//! `airhouse`, `agentic-runtime`, and `agentic-analytics`.
//!
//! Unlike `airhouse::migration`, there is no legacy pre-stamping step: these
//! tables have never lived in the central migrator, so both tracking tables
//! start empty on every deployment.
//!
//! **The squash is free only while this feature is undeployed.** Five
//! migrations became one because nothing has ever run them in production —
//! that is what makes rewriting history harmless. It is not harmless for any
//! database that DID run the earlier build: a review app, a shared staging box,
//! a colleague's laptop. Each needs the one-line trim below, by hand, and the
//! symptom is SeaORM refusing to start, which reads as a broken build rather
//! than a ledger that needs a delete. Fresh databases and CI are unaffected.
//!
//! Squashing again after merge would not be free, and should not be done.
//!
//! The trim — the tables are already in the right shape, so nothing is rebuilt.
//! It spares the later migrations, which were never part of the squash:
//!
//! ```sql
//! DELETE FROM seaql_migrations_oltp
//!  WHERE version NOT IN ('m20260804_000001_create_oltp_tables',
//!                        'm20260929_000001_create_oltp_branches');
//! ```
//!
//! A fresh database is unaffected.

mod m20260804_000001_create_oltp_tables;
mod m20260929_000001_create_oltp_branches;
mod m20261102_000001_create_oltp_env_branches;
mod m20261118_000001_oltp_branch_platform_version;
mod m20261118_000002_oltp_env_branch_platform_version;
mod m20261118_000003_oltp_env_branch_platform_cut;

use sea_orm::DatabaseConnection;
use sea_orm_migration::prelude::*;

pub struct OltpMigrator;

#[async_trait::async_trait]
impl MigratorTrait for OltpMigrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            // The squash: the four alters that followed the original create
            // were history with no audience while nothing had deployed it.
            Box::new(m20260804_000001_create_oltp_tables::Migration),
            // Appended, never squashed in — see the module doc.
            Box::new(m20260929_000001_create_oltp_branches::Migration),
            // Its own tables, not a new `oltp_branches.kind`: a reverted binary
            // decodes every `kind` it finds.
            Box::new(m20261102_000001_create_oltp_env_branches::Migration),
            // The platform version a staging branch carries, so the events
            // outbox can bring a branch cut before it current.
            Box::new(m20261118_000001_oltp_branch_platform_version::Migration),
            // The same for a sandbox's own branch, whose outbox events now
            // reach (app events §6.7).
            Box::new(m20261118_000002_oltp_env_branch_platform_version::Migration),
            // The cut that version was recorded on, so a reset by a binary
            // that does not know the version is never trusted with it.
            Box::new(m20261118_000003_oltp_env_branch_platform_cut::Migration),
        ]
    }

    fn migration_table_name() -> sea_orm::DynIden {
        Alias::new("seaql_migrations_oltp").into_iden()
    }

    oxy_migration_tolerance::tolerate_schema_ahead!();
}

/// Run the OLTP migrator. Call from the host's startup migration sequence
/// **after** the central migrator, since `oltp_tenants` has an FK to
/// `organizations`.
pub async fn up(db: &DatabaseConnection) -> Result<(), DbErr> {
    OltpMigrator::up(db, None).await
}
