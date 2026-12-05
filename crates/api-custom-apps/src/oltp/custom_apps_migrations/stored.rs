//! A build's declared migrations, re-read from the stored bundle.
//!
//! A publish has its bundle in hand and declares its migrations from it
//! ([`super::declare`], [`super::declare_airhouse`]). Every other move of
//! production's pointer — `oxyc promote`, `oxyc rollback`, the console's
//! *Make Live* and rollback, *promote latest* — has only the build row, and
//! still applies the build's pending files before the pointer moves
//! (environments design §5.5a, ruling 4). So the files are read back out of
//! the build store (`<dir>/*.sql` under the build's prefix) and declared by
//! the very same functions, against the manifest the build recorded: the
//! same files, the same checksums, the same rules.
//!
//! A build whose manifest declares no migrations reads nothing from the
//! store, so an app with no tables — and every build older than migrations —
//! pays no object-store round trip on a promote.

use sea_orm::DatabaseConnection;
use uuid::Uuid;

use super::apply::read_ledger;
use super::plan::plan;
use super::types::{
    DeclaredMigration, MigrationError, MigrationTarget, STORE_AIRHOUSE, STORE_OLTP,
};

// What a stored build declares, and how many files a rollback's target lacks:
// `oxy-custom-apps`' since domain CA3, re-exported at their old paths.
pub use oxy_custom_apps::app_migrations::declared::{StoredMigrations, files_not_in};
pub use oxy_custom_apps::declared_migrations::declared_in_build;

/// The files of `declared` production's ledger has not recorded yet, per
/// store: what a production move would apply before the pointer moves. An
/// edited or renamed file is the same `Err` the apply would answer.
pub async fn pending_in_production(
    db: &DatabaseConnection,
    app_id: Uuid,
    declared: &StoredMigrations,
) -> Result<(Vec<String>, Vec<String>), MigrationError> {
    Ok((
        pending_in(db, app_id, STORE_OLTP, &declared.oltp).await?,
        pending_in(db, app_id, STORE_AIRHOUSE, &declared.airhouse).await?,
    ))
}

/// [`pending_in_production`] for one store. No ledger read for no files.
async fn pending_in(
    db: &DatabaseConnection,
    app_id: Uuid,
    store_name: &str,
    files: &[DeclaredMigration],
) -> Result<Vec<String>, MigrationError> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let ledger = read_ledger(db, app_id, store_name, &MigrationTarget::Production).await?;
    Ok(plan(files, &ledger)?
        .into_iter()
        .map(|m| m.filename.clone())
        .collect())
}
