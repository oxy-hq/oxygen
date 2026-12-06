//! What staff see of an app's change stream (`oxyc oltp changes status`) from
//! the platform database: its org's mark and its writer's holds. Down from
//! `oxy-api-custom-apps`' `oltp_changes::status` in custom-apps split C5-prep,
//! so the staff console's data-flow view reads them without the relay. The
//! rows waiting in the store's `oxy_changes.log` open the store, so they are
//! read through the `OltpChangeStatus` port
//! ([`crate::ports::OltpChangeStatus::backlog`]).

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use sea_orm::{ConnectionTrait, DatabaseBackend, DbErr, Statement};
use serde::Serialize;
use uuid::Uuid;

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
