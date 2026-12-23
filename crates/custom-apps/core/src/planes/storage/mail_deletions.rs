//! Removing the inbound mail of apps that are gone: what the
//! `app_mail_deletions` rows name (a trigger on `apps` writes one for every
//! deleted app, whichever delete took it).
//!
//! Only mail: the held messages, the receipts, the log, the allowed senders, and
//! what was delivered under `mail/` in each of the app's silos. The rest of a
//! deleted org's files is not this sweep's.
//!
//! It removes only apps this database recorded as deleted. Deployments may
//! share a bucket, so "a prefix whose app is not in my database" would be
//! another deployment's mail.

use oxy_shared::custom_app_environment::AppEnvironment;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use uuid::Uuid;

use super::environments::{local_folders, silo_roots};
use super::held_mail::{self, HELD_ROOT};
use super::mail_log::{self, LOG_ROOT};
use super::mail_receipts::{self, RECEIPTS_ROOT};
use super::{ListPage, StorageError, bucket, local, mail_senders, ops, s3};

/// Apps cleared per pass.
const BATCH: i64 = 20;

/// Where a delivered message's parts sit in a silo.
const DELIVERED: &str = "mail/";

/// Due rows: recorded ten minutes ago or more, so a message on its way when the
/// app went has landed, and never an app that exists.
const DUE_SQL: &str = "SELECT d.app_id FROM app_mail_deletions d \
     WHERE d.deleted_at < now() - interval '10 minutes' \
       AND NOT EXISTS (SELECT 1 FROM apps a WHERE a.id = d.app_id) \
     ORDER BY d.deleted_at LIMIT $1";

/// Clear a batch of deleted apps' mail; how many were cleared. A failure keeps
/// the row, so the next pass tries again.
pub async fn sweep(db: &DatabaseConnection) -> Result<usize, DbErr> {
    let statement =
        |sql: &str, value| Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, [value]);
    let mut cleared = 0;
    for row in db.query_all_raw(statement(DUE_SQL, BATCH.into())).await? {
        let app_id: Uuid = row.try_get("", "app_id")?;
        if let Err(e) = delete_app_mail(app_id).await {
            tracing::warn!(%app_id, error = %e, "a deleted app's mail could not be removed; will retry");
            continue;
        }
        let done = "DELETE FROM app_mail_deletions WHERE app_id = $1";
        db.execute_raw(statement(done, app_id.into())).await?;
        cleared += 1;
    }
    Ok(cleared)
}

/// Remove every trace of the app's inbound mail, in every environment.
/// Idempotent.
pub async fn delete_app_mail(app_id: Uuid) -> Result<(), StorageError> {
    delete_app_intake(app_id).await?;
    for silo in silos(app_id).await? {
        delete_under(&format!("{silo}{DELIVERED}")).await?;
    }
    Ok(())
}

/// The part of [`delete_app_mail`] outside the app's silos.
pub(super) async fn delete_app_intake(app_id: Uuid) -> Result<(), StorageError> {
    for root in [HELD_ROOT, RECEIPTS_ROOT, LOG_ROOT] {
        for prefix in environment_folders(&format!("{root}{app_id}~")).await? {
            delete_under(&prefix).await?;
        }
    }
    mail_senders::delete_app(app_id).await
}

/// `<stem><env>/` for each environment there is. The bucket takes the stem as a
/// raw prefix; on disk a prefix is a folder, so each is named.
async fn environment_folders(stem: &str) -> Result<Vec<String>, StorageError> {
    match bucket() {
        Some(_) => Ok(vec![stem.to_string()]),
        None => local_folders(stem).await,
    }
}

/// Each silo of the app, named in full: production's and every environment's.
async fn silos(app_id: Uuid) -> Result<Vec<String>, StorageError> {
    let mut silos = Vec::new();
    for root in silo_roots(app_id).await? {
        if root.ends_with('/') {
            silos.push(root);
        } else {
            let page = |cursor| ops::list_raw(&root, 1000, cursor);
            silos.extend(folders_under(&root, page).await?);
        }
    }
    Ok(silos)
}

/// The distinct `<stem><env>/` folders among the keys under the raw prefix
/// `stem`, which `list` answers a page of from a cursor, paged to the end.
async fn folders_under<F, Fut>(stem: &str, list: F) -> Result<Vec<String>, StorageError>
where
    F: Fn(Option<String>) -> Fut,
    Fut: Future<Output = Result<ListPage, StorageError>>,
{
    let mut folders: Vec<String> = Vec::new();
    let mut cursor = None;
    loop {
        let page = list(cursor.take()).await?;
        for object in &page.objects {
            let Some((env, _)) = object.key[stem.len()..].split_once('/') else {
                continue;
            };
            let folder = format!("{stem}{env}/");
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        match page.cursor {
            Some(next) if page.has_more => cursor = Some(next),
            _ => return Ok(folders),
        }
    }
}

/// Remove one environment's held mail, receipts, log and allowed senders (a sandbox
/// is being torn down).
pub(super) async fn delete_environment_intake(
    app_id: Uuid,
    environment: &AppEnvironment,
) -> Result<(), StorageError> {
    delete_under(&held_mail::prefix(app_id, environment)).await?;
    delete_under(&mail_receipts::prefix(app_id, environment)).await?;
    delete_under(&mail_log::prefix(app_id, environment)).await?;
    mail_senders::delete_environment(app_id, environment).await
}

async fn delete_under(prefix: &str) -> Result<(), StorageError> {
    match bucket() {
        Some(bucket) => s3::delete_prefix(&bucket, prefix).await,
        None => local::delete_prefix(prefix).await,
    }
}

#[cfg(test)]
#[path = "mail_deletions_tests.rs"]
mod tests;
