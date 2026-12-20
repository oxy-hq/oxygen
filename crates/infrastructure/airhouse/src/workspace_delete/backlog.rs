//! What is still waiting to be removed: the staff console's view of
//! `airhouse_tenant_deletions`.
//!
//! The sweeper removes a deleted workspace's tenant and then its record, so a
//! row here is a tenant still in Airhouse whose workspace is gone. One that
//! stays is either waiting its turn (a minute or two) or failing, and
//! `attempts` and `last_error` say which. Nothing about it was visible outside
//! the log before.

use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use serde::Serialize;
use uuid::Uuid;

/// The most rows one read returns; `total` says when there are more.
pub const BACKLOG_LIMIT: i64 = 200;

/// One tenant waiting to be removed. Times are RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingRemoval {
    pub tenant_id: String,
    /// The deleted workspace. It has no row any more, so no name and no org.
    pub workspace_id: Uuid,
    /// Whether a service account is still to be revoked with the tenant.
    pub has_service_account: bool,
    /// When the workspace was deleted: how long the tenant has been waiting.
    pub waiting_since: String,
    /// Removals tried so far. A sweeper claims a row by counting it, so a row
    /// being removed right now already reads 1.
    pub attempts: i32,
    /// When the sweeper next takes it. In the past, it is due.
    pub next_attempt_at: String,
    /// Why the last try failed. `None` for a row not yet tried, or being tried.
    pub last_error: Option<String>,
}

/// The oldest waiting removals, and how many wait in all.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemovalBacklog {
    pub rows: Vec<PendingRemoval>,
    pub total: u64,
}

/// Oldest first, up to [`BACKLOG_LIMIT`].
pub async fn read(db: &DatabaseConnection) -> Result<RemovalBacklog, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT airhouse_tenant_id, workspace_id, \
                    (service_account_id IS NOT NULL) AS has_service_account, \
                    created_at AS waiting_since, \
                    attempts, \
                    next_attempt_at, \
                    last_error \
             FROM airhouse_tenant_deletions \
             ORDER BY created_at, airhouse_tenant_id \
             LIMIT $1",
            [BACKLOG_LIMIT.into()],
        ))
        .await?;
    let total = db
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT count(*) AS n FROM airhouse_tenant_deletions",
        ))
        .await?
        .map(|r| r.try_get::<i64>("", "n"))
        .transpose()?
        .unwrap_or(0);
    let rows = rows
        .iter()
        .map(|row| {
            Ok(PendingRemoval {
                tenant_id: row.try_get("", "airhouse_tenant_id")?,
                workspace_id: row.try_get("", "workspace_id")?,
                has_service_account: row.try_get("", "has_service_account")?,
                waiting_since: row
                    .try_get::<chrono::DateTime<chrono::Utc>>("", "waiting_since")?
                    .to_rfc3339(),
                attempts: row.try_get("", "attempts")?,
                next_attempt_at: row
                    .try_get::<chrono::DateTime<chrono::Utc>>("", "next_attempt_at")?
                    .to_rfc3339(),
                last_error: row.try_get("", "last_error")?,
            })
        })
        .collect::<Result<_, DbErr>>()?;
    Ok(RemovalBacklog {
        rows,
        total: total.max(0) as u64,
    })
}
