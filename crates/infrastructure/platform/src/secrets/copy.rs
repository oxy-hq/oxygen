//! Copy one workspace secret to another workspace **by reference**: the value is
//! opened and sealed again here, inside one transaction, and never returned.
//!
//! Why it lives beside [`SecretManagerService`]: a value is sealed bound to its
//! project and name (`secrets::binding`), so a row cannot be copied as bytes. It
//! has to be opened under the source's project and sealed under the destination's,
//! and only this module's neighbour holds the key and the framing. The caller (an
//! admin route) decides who may do it; this decides nothing about access.
//!
//! **The value is not an output.** [`CopiedSecret`] carries the destination row's
//! identity and what happened, nothing else, and [`CopyError`] names no value in
//! any variant, so there is nothing a caller could serialize by mistake. The
//! plaintext exists as one local in [`SecretManagerService::copy_secret_to`] and
//! is never logged.

use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseBackend, EntityTrait, QueryFilter, Set,
    Statement,
};
use uuid::Uuid;

use entity::secrets::{self, ActiveModel as SecretActiveModel, Entity as Secret};
use oxy_shared::errors::OxyError;

use super::secret_manager::{SecretManagerService, SecretWrite};

/// What a copy left in the destination. No value, by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopiedSecret {
    /// The destination row's id (kept when it was replaced).
    pub id: Uuid,
    pub name: String,
    /// The destination workspace.
    pub workspace_id: Uuid,
    /// `Created` when the destination had no such secret, `Updated` when
    /// `overwrite` replaced its value.
    pub write: SecretWrite,
}

/// Why a copy did not happen. Hand-written, with no value in any variant.
#[derive(Debug)]
pub enum CopyError {
    /// The source workspace holds no active secret of that name.
    SourceNotFound,
    /// The destination already holds that name and `overwrite` was not set.
    DestinationExists,
    /// The name is not one a workspace secret may have (empty, a `/` of the
    /// app-scoped namespace, a character outside the charset, too long).
    InvalidName(String),
    /// The store failed, or the source value could not be opened by this process.
    Store(OxyError),
}

impl std::fmt::Display for CopyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CopyError::SourceNotFound => f.write_str("the source workspace has no such secret"),
            CopyError::DestinationExists => {
                f.write_str("the destination workspace already has a secret of that name")
            }
            CopyError::InvalidName(why) => f.write_str(why),
            CopyError::Store(_) => f.write_str("the secret store failed"),
        }
    }
}

impl std::error::Error for CopyError {}

impl From<OxyError> for CopyError {
    fn from(e: OxyError) -> Self {
        CopyError::Store(e)
    }
}

fn db_err(e: sea_orm::DbErr) -> CopyError {
    CopyError::Store(OxyError::Database(e.to_string()))
}

/// The active row of `name` in `project_id`, if any.
async fn active_row<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    name: &str,
) -> Result<Option<secrets::Model>, CopyError> {
    Secret::find()
        .filter(secrets::Column::ProjectId.eq(project_id))
        .filter(secrets::Column::Name.eq(name))
        .filter(secrets::Column::IsActive.eq(true))
        .one(db)
        .await
        .map_err(db_err)
}

/// Take the destination's advisory lock on (project, name).
///
/// It serializes one copy against another copy of the same name, and against
/// `set_app_secret_in` (app-scoped names, which a copy refuses). The tenant routes'
/// `create_secret` and `update_secret` take no lock, so a copy racing a create of
/// the same name in the destination can still leave two active rows: the table has
/// no unique constraint on active names. Closing that needs `create_secret` to take
/// this lock too, which is its own change.
async fn lock_destination<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    name: &str,
) -> Result<(), CopyError> {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "SELECT pg_advisory_xact_lock($1)",
        [SecretManagerService::advisory_lock_key(project_id, name).into()],
    ))
    .await
    .map_err(db_err)?;
    Ok(())
}

impl SecretManagerService {
    /// Copy this workspace's secret `name` to `destination`.
    ///
    /// Run it inside the caller's transaction (`db`), so the copy and whatever the
    /// caller records beside it (the audit rows) commit together. A destination of
    /// that name is refused (`DestinationExists`) unless `overwrite`, which replaces
    /// its value the way `update_secret` rotates one: the row, its id and its
    /// description stay. A new destination row takes the source's description.
    ///
    /// Workspace secrets only: a name with a `/` belongs to the app-scoped
    /// namespace (`apps/<id>/…`) and is refused.
    pub async fn copy_secret_to<C>(
        &self,
        db: &C,
        destination: &SecretManagerService,
        name: &str,
        overwrite: bool,
        actor: Uuid,
    ) -> Result<CopiedSecret, CopyError>
    where
        C: ConnectionTrait,
    {
        check_name(name)?;

        // Serialize copies into the destination's (project, name): the table has no
        // unique constraint on active names, so two concurrent copies would both see
        // "absent" and both insert. It does not serialize against the tenant create
        // route, which takes no lock (see `lock_destination`).
        lock_destination(db, destination.project_id, name).await?;

        let source = active_row(db, self.project_id, name)
            .await?
            .ok_or(CopyError::SourceNotFound)?;
        let existing = active_row(db, destination.project_id, name).await?;
        if existing.is_some() && !overwrite {
            return Err(CopyError::DestinationExists);
        }

        let sealed = self.reseal_for(destination, name, &source.encrypted_value)?;
        let write = Write {
            sealed,
            actor,
            description: source.description,
        };
        write_destination(db, destination.project_id, name, existing, write).await
    }

    /// The only place the plaintext exists: opened for this project and name,
    /// sealed for `destination`'s, dropped when this returns.
    fn reseal_for(
        &self,
        destination: &SecretManagerService,
        name: &str,
        sealed_here: &str,
    ) -> Result<String, CopyError> {
        let plaintext = self.decrypt_value(name, sealed_here)?;
        let plaintext = Self::sanitize_secret_value(&plaintext)?;
        Ok(destination.encrypt_value(name, &plaintext)?)
    }
}

/// Workspace secrets only, and a name the store accepts.
fn check_name(name: &str) -> Result<(), CopyError> {
    if name.contains('/') {
        return Err(CopyError::InvalidName(
            "app-scoped secrets (names containing '/') cannot be copied".to_string(),
        ));
    }
    SecretManagerService::validate_secret_name(name).map_err(|e| match e {
        OxyError::SecretManager(why) => CopyError::InvalidName(why),
        other => CopyError::Store(other),
    })
}

/// What a write to the destination carries: the sealed value, who wrote it, and the
/// description a new row takes.
struct Write {
    sealed: String,
    actor: Uuid,
    description: Option<String>,
}

/// Replace the `existing` destination row's value, or insert a new row.
async fn write_destination<C: ConnectionTrait>(
    db: &C,
    project_id: Uuid,
    name: &str,
    existing: Option<secrets::Model>,
    write: Write,
) -> Result<CopiedSecret, CopyError> {
    let now = chrono::Utc::now();
    let (saved, how) = match existing {
        Some(row) => {
            let mut model: SecretActiveModel = row.into();
            model.encrypted_value = Set(write.sealed);
            model.updated_at = Set(now.into());
            model.updated_by = Set(Some(write.actor));
            (
                model.update(db).await.map_err(db_err)?,
                SecretWrite::Updated,
            )
        }
        None => {
            let model = SecretActiveModel {
                id: Set(Uuid::new_v4()),
                name: Set(name.to_string()),
                encrypted_value: Set(write.sealed),
                description: Set(write.description),
                created_at: Set(now.into()),
                updated_at: Set(now.into()),
                created_by: Set(write.actor),
                updated_by: sea_orm::ActiveValue::NotSet,
                is_active: Set(true),
                project_id: Set(project_id),
            };
            (
                model.insert(db).await.map_err(db_err)?,
                SecretWrite::Created,
            )
        }
    };
    Ok(CopiedSecret {
        id: saved.id,
        name: saved.name,
        workspace_id: project_id,
        write: how,
    })
}
