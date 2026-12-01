//! What staff see of an app's change stream (`oxyc oltp changes status`):
//! its org's production mark, its writer's holds, and, only when asked, the
//! rows waiting in the store's `oxy_changes.log`.
//!
//! The mark and the holds are the platform database's, so reading them never
//! opens the store. The backlog is the store's, and opening it wakes a
//! suspended compute, which is why the caller asks for it on purpose
//! (`?backlog=true`) rather than getting it with every status.

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use oxy_oltp::changes::pin_session_sql;
use oxy_oltp::connect::pg_detail;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, DbErr, Statement};
use serde::Serialize;
use uuid::Uuid;

use super::owner::{current_tenant, owner_client};
use super::relay::{BASELINE_STATEMENT_TIMEOUT, BEGIN_LOCK_TIMEOUT};

/// The org's mark (`oltp_change_relays`), as staff read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkStatus {
    /// When the store last logged a change.
    pub nudged_at: Option<DateTime<Utc>>,
    /// When the newest pass that left nothing waiting began.
    pub drain_started_at: Option<DateTime<Utc>>,
    /// Since when work has waited; `None` when nothing does.
    pub pending_since: Option<DateTime<Utc>>,
    /// Failed passes in a row.
    pub failures: i32,
    /// Before when a backed-off mark is not due, unless nudged since.
    pub retry_after: Option<DateTime<Utc>>,
    /// The least time between passes staff set; `None` for the relay's own.
    pub min_interval_secs: Option<i32>,
}

/// One hold on the app's writer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HoldStatus {
    /// The held table; `None` when the writer's whole stream is held.
    pub table: Option<String>,
    pub reason: String,
    pub since: DateTime<Utc>,
}

/// An app's change stream, as `GET …/oltp-changes/status` answers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    /// `None` when the org has no mark: nothing was ever nudged or set.
    pub mark: Option<MarkStatus>,
    pub holds: Vec<HoldStatus>,
    /// Rows waiting in the log, by table; `None` unless asked for.
    pub backlog: Option<BTreeMap<String, i64>>,
}

/// The mark of `org_id`'s `environment`, if it has one.
pub async fn mark(
    db: &impl ConnectionTrait,
    org_id: Uuid,
    environment: &str,
) -> Result<Option<MarkStatus>, DbErr> {
    let row = db
        .query_one_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT nudged_at, drain_started_at, pending_since, failures, retry_after, \
                    min_interval_secs \
               FROM oltp_change_relays WHERE org_id = $1 AND environment = $2",
            [org_id.into(), environment.into()],
        ))
        .await?;
    row.map(|row| {
        Ok(MarkStatus {
            nudged_at: row.try_get("", "nudged_at")?,
            drain_started_at: row.try_get("", "drain_started_at")?,
            pending_since: row.try_get("", "pending_since")?,
            failures: row.try_get("", "failures")?,
            retry_after: row.try_get("", "retry_after")?,
            min_interval_secs: row.try_get("", "min_interval_secs")?,
        })
    })
    .transpose()
}

/// Every hold on `writer` in `org_id`'s `environment`, the whole stream's
/// first, then by table.
pub async fn holds(
    db: &impl ConnectionTrait,
    org_id: Uuid,
    environment: &str,
    writer: &str,
) -> Result<Vec<HoldStatus>, DbErr> {
    let holds = read_holds(db, org_id, environment, Some(writer)).await?;
    Ok(holds.into_iter().map(|(_, hold)| hold).collect())
}

/// Every hold in `org_id`'s `environment`, each with its writer, by writer
/// and then table: one read for a page that shows every app of the org.
pub async fn holds_by_writer(
    db: &impl ConnectionTrait,
    org_id: Uuid,
    environment: &str,
) -> Result<Vec<(String, HoldStatus)>, DbErr> {
    read_holds(db, org_id, environment, None).await
}

/// The holds of one writer, or of every writer with `None`.
async fn read_holds(
    db: &impl ConnectionTrait,
    org_id: Uuid,
    environment: &str,
    writer: Option<&str>,
) -> Result<Vec<(String, HoldStatus)>, DbErr> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            DatabaseBackend::Postgres,
            "SELECT writer, table_name, reason, held_at FROM oltp_change_holds \
              WHERE org_id = $1 AND environment = $2 AND ($3::text IS NULL OR writer = $3) \
              ORDER BY writer, table_name",
            [
                org_id.into(),
                environment.into(),
                writer.map(str::to_owned).into(),
            ],
        ))
        .await?;
    rows.iter()
        .map(|row| {
            let table: String = row.try_get("", "table_name")?;
            let hold = HoldStatus {
                table: (!table.is_empty()).then_some(table),
                reason: row.try_get("", "reason")?,
                since: row.try_get("", "held_at")?,
            };
            Ok((row.try_get("", "writer")?, hold))
        })
        .collect()
}

/// `$1 writer`: the writer's rows waiting in the log, by table.
const BACKLOG_SQL: &str = "SELECT table_name, count(*)::bigint AS rows FROM oxy_changes.log \
     WHERE writer = $1::text GROUP BY table_name ORDER BY table_name";

/// The rows `writer` has waiting in `org_id`'s store, by table, read as the
/// store's owner under the baselines' statement timeout, so a long log cannot
/// hold the request. An org with no store that captures has nothing waiting.
pub async fn backlog(
    db: &DatabaseConnection,
    org_id: Uuid,
    writer: &str,
) -> Result<BTreeMap<String, i64>, String> {
    let Some(tenant) = current_tenant(db, org_id, false).await? else {
        return Ok(BTreeMap::new());
    };
    let mut owner = owner_client(&tenant, "oxy_changes status").await?;
    let doing = |e: tokio_postgres::Error| format!("read the change log: {}", pg_detail(&e));
    let txn = owner.transaction().await.map_err(doing)?;
    let pin = pin_session_sql(BEGIN_LOCK_TIMEOUT, BASELINE_STATEMENT_TIMEOUT);
    txn.batch_execute(&pin).await.map_err(doing)?;
    let rows = txn.query(BACKLOG_SQL, &[&writer]).await.map_err(doing)?;
    txn.commit().await.map_err(doing)?;
    rows.iter()
        .map(|row| {
            let table: String = row.try_get("table_name").map_err(doing)?;
            let count: i64 = row.try_get("rows").map_err(doing)?;
            Ok((table, count))
        })
        .collect()
}
