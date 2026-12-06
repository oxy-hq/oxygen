//! A custom app's migration ledger, read back: what production has recorded,
//! and which of a build's declared files it has not.

use std::collections::HashMap;

use entity::custom_app_migrations;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};
use uuid::Uuid;

use super::declared::StoredMigrations;
use super::plan::plan;
use super::types::{
    DeclaredMigration, MigrationError, MigrationTarget, STORE_AIRHOUSE, STORE_OLTP,
};

/// `filename -> checksum` for one app's files in one store and target.
///
/// The target is what [`plan`] is planning *for*: a file applied to a
/// non-production target is not applied to production, and reading it as if it
/// were is how a promote would skip production's DDL.
pub async fn read_ledger(
    db: &DatabaseConnection,
    app_id: Uuid,
    store: &str,
    target: &MigrationTarget,
) -> Result<HashMap<String, String>, MigrationError> {
    Ok(custom_app_migrations::Entity::find()
        .filter(custom_app_migrations::Column::AppId.eq(app_id))
        .filter(custom_app_migrations::Column::Store.eq(store))
        .filter(custom_app_migrations::Column::Target.eq(target.as_key()))
        .all(db)
        .await
        .map_err(|e| MigrationError::Db(e.to_string()))?
        .into_iter()
        .map(|r| (r.filename, r.checksum))
        .collect())
}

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
