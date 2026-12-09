//! The Airhouse sink for a run's detail (ruling R3): the summaries only (`DetailRow`, R11),
//! in the platform-owned `oxy_decision.run_detail` table of the workspace's Airhouse, one
//! SQL row per quantile of a cell.
//!
//! The table has no keys (DuckLake has no indexes, primary keys or unique constraints), so a
//! re-claimed task that appends a run's detail again leaves duplicates; readers dedupe on
//! `(run_id, candidate, entity, t, field, quantile)`, newest append winning. DDL runs once per
//! process and workspace as Admin; inserts run as Writer, simple-query with escaped literals,
//! in chunks of [`CHUNK_ROWS`] (the shared tenant client, `airhouse::tenant`).
//!
//! No Airhouse for the workspace is not an error of the run: the detail is
//! `Unavailable("no Airhouse")`, recorded in `decision_runs.detail_status`.

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use airhouse::tenant::{self as cam, AirhouseError, escape::sql_str};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use oxy_decision::DetailRow;
use tokio_postgres::SimpleQueryMessage;
use uuid::Uuid;

use super::detail::{DetailFilter, DetailSink, DetailStatus};

/// SQL rows per INSERT statement.
pub const CHUNK_ROWS: usize = 1000;
/// The most detail rows (cells) a read is meant to return; the sink fetches one more so the
/// caller can tell it was cut short. A filter `limit` of 0 means this.
pub const MAX_READ_ROWS: u32 = 10_000;
/// Why a run has no detail when its workspace has no Airhouse.
pub const NO_AIRHOUSE: &str = "no Airhouse";
/// Why a delete failed in a process with Airhouse turned off: the workspace may still have
/// rows there, which a process with Airhouse configured can delete (DE-12 review F2).
pub const AIRHOUSE_OFF_HERE: &str = "Airhouse is not configured in this process";

const TABLE: &str = "oxy_decision.run_detail";
const CREATE_SCHEMA: &str = "CREATE SCHEMA IF NOT EXISTS oxy_decision";
const CREATE_TABLE: &str = "CREATE TABLE IF NOT EXISTS oxy_decision.run_detail (\
    run_id VARCHAR, candidate INTEGER, entity VARCHAR, t INTEGER, field VARCHAR, \
    quantile VARCHAR, value DOUBLE, recorded_at TIMESTAMP)";

/// Why a store call did not return.
#[derive(Debug)]
pub enum StoreError {
    /// The workspace has no Airhouse tenant.
    NoAirhouse,
    /// Airhouse is not configured in this process (`AirhouseError::Disabled`): a fact about
    /// the process, not the workspace.
    Disabled,
    Failed(String),
}

/// The Airhouse behind the sink, so the sink is testable without one.
#[async_trait]
pub trait DetailStore: Send + Sync {
    /// The schema and table exist (DDL as Admin, once per process and workspace).
    async fn ensure(&self, workspace_id: Uuid) -> Result<(), StoreError>;
    /// One statement as Writer.
    async fn exec(&self, workspace_id: Uuid, sql: &str) -> Result<(), StoreError>;
    /// One SELECT as Reader: each row's cells as text.
    async fn query(
        &self,
        workspace_id: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError>;
}

/// `INSERT` statements for `rows`, at most `chunk` SQL rows each.
pub fn insert_statements(
    run_id: Uuid,
    rows: &[DetailRow],
    recorded_at: DateTime<Utc>,
    chunk: usize,
) -> Vec<String> {
    let at = sql_str(&recorded_at.format("%Y-%m-%d %H:%M:%S%.6f").to_string());
    let run = sql_str(&run_id.to_string());
    let tuples = rows.iter().flat_map(|r| {
        let (run, at) = (&run, &at);
        r.quantiles.iter().map(move |(q, v)| {
            let value = match v {
                // Exponent form: `1e300` is 5 bytes, not a 301-digit literal.
                Some(v) if v.is_finite() => format!("{v:e}"),
                _ => "NULL".to_string(),
            };
            format!(
                "({run}, {}, {}, {}, {}, {}, {value}, {at})",
                r.candidate,
                sql_str(&r.entity),
                r.t,
                sql_str(&r.field),
                sql_str(q),
            )
        })
    });
    let tuples: Vec<String> = tuples.collect();
    tuples
        .chunks(chunk.max(1))
        .map(|c| {
            format!(
                "INSERT INTO {TABLE} (run_id, candidate, entity, t, field, quantile, value, \
                 recorded_at) VALUES\n{}",
                c.join(",\n")
            )
        })
        .collect()
}

/// The SELECT behind a read: newest append per key, at most `limit` cells.
pub fn select_sql(run_id: Uuid, filter: &DetailFilter) -> String {
    let mut wheres = vec![format!("run_id = {}", sql_str(&run_id.to_string()))];
    if let Some(c) = filter.candidate {
        wheres.push(format!("candidate = {c}"));
    }
    if let Some(e) = &filter.entity {
        wheres.push(format!("entity = {}", sql_str(e)));
    }
    if let Some(keys) = &filter.within {
        // Never empty from `read_detail`; `FALSE` keeps an empty list valid SQL anyway.
        match keys.is_empty() {
            true => wheres.push("FALSE".to_string()),
            false => {
                let keys: Vec<String> = keys.iter().map(|k| sql_str(k)).collect();
                wheres.push(format!("entity IN ({})", keys.join(", ")));
            }
        }
    }
    if let Some(f) = &filter.field {
        wheres.push(format!("field = {}", sql_str(f)));
    }
    let limit = match filter.limit {
        0 => MAX_READ_ROWS,
        n => n.min(MAX_READ_ROWS + 1),
    };
    format!(
        "WITH d AS (SELECT candidate, entity, t, field, quantile, value, \
         row_number() OVER (PARTITION BY run_id, candidate, entity, t, field, quantile \
         ORDER BY recorded_at DESC) AS rn FROM {TABLE} WHERE {}), \
         k AS (SELECT DISTINCT candidate, entity, t, field FROM d WHERE rn = 1 \
         ORDER BY candidate, entity, t, field LIMIT {limit}) \
         SELECT d.candidate, d.entity, d.t, d.field, d.quantile, d.value FROM d \
         JOIN k USING (candidate, entity, t, field) WHERE d.rn = 1 \
         ORDER BY d.candidate, d.entity, d.t, d.field, d.quantile",
        wheres.join(" AND ")
    )
}

type CellKey = (usize, String, usize, String);

/// Rows back into `DetailRow`s, a repeated `(cell, quantile)` collapsing to its last value.
fn rows_from(cells: Vec<Vec<Option<String>>>) -> Result<Vec<DetailRow>, String> {
    let mut by_cell: BTreeMap<CellKey, BTreeMap<String, Option<f64>>> = BTreeMap::new();
    for row in cells {
        let [c, e, t, f, q, v] = <[Option<String>; 6]>::try_from(row)
            .map_err(|r| format!("a detail row has {} columns, not 6", r.len()))?;
        let num = |x: Option<String>, what: &str| {
            x.as_deref()
                .and_then(|s| s.parse::<usize>().ok())
                .ok_or_else(|| format!("detail row: bad {what}"))
        };
        let key = (
            num(c, "candidate")?,
            e.ok_or("detail row: no entity")?,
            num(t, "t")?,
            f.ok_or("detail row: no field")?,
        );
        let value = v
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite());
        by_cell
            .entry(key)
            .or_default()
            .insert(q.ok_or("detail row: no quantile")?, value);
    }
    Ok(by_cell
        .into_iter()
        .map(|((candidate, entity, t, field), quantiles)| DetailRow {
            candidate,
            entity,
            t,
            field,
            quantiles,
        })
        .collect())
}

fn failed(e: StoreError) -> Result<DetailStatus, String> {
    match e {
        StoreError::NoAirhouse | StoreError::Disabled => {
            Ok(DetailStatus::Unavailable(NO_AIRHOUSE.to_string()))
        }
        StoreError::Failed(why) => Err(why),
    }
}

/// A run's detail in the workspace's Airhouse.
pub struct AirhouseDetailSink {
    store: Arc<dyn DetailStore>,
}

impl AirhouseDetailSink {
    pub fn new(store: Arc<dyn DetailStore>) -> Self {
        Self { store }
    }

    /// The sink over the process's Airhouse.
    pub fn production() -> Self {
        Self::new(Arc::new(LiveStore))
    }
}

#[async_trait]
impl DetailSink for AirhouseDetailSink {
    async fn write(
        &self,
        workspace_id: Uuid,
        run_id: Uuid,
        rows: &[DetailRow],
    ) -> Result<DetailStatus, String> {
        if rows.is_empty() {
            return Ok(DetailStatus::Written { rows: 0 });
        }
        if let Err(e) = self.store.ensure(workspace_id).await {
            return failed(e);
        }
        for sql in insert_statements(run_id, rows, Utc::now(), CHUNK_ROWS) {
            if let Err(e) = self.store.exec(workspace_id, &sql).await {
                return failed(e);
            }
        }
        Ok(DetailStatus::Written { rows: rows.len() })
    }

    async fn read(
        &self,
        workspace_id: Uuid,
        run_id: Uuid,
        filter: DetailFilter,
    ) -> Result<Vec<DetailRow>, String> {
        let sql = select_sql(run_id, &filter);
        match self.store.query(workspace_id, &sql).await {
            Ok(cells) => rows_from(cells),
            Err(StoreError::NoAirhouse | StoreError::Disabled) => Err(NO_AIRHOUSE.to_string()),
            Err(StoreError::Failed(why)) => Err(why),
        }
    }

    async fn delete(&self, workspace_id: Uuid, run_ids: &[Uuid]) -> Result<(), String> {
        if run_ids.is_empty() {
            return Ok(());
        }
        let result = match self.store.ensure(workspace_id).await {
            Ok(()) => self.store.exec(workspace_id, &delete_sql(run_ids)).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => Ok(()),
            Err(StoreError::NoAirhouse) => Err(NO_AIRHOUSE.to_string()),
            Err(StoreError::Disabled) => Err(AIRHOUSE_OFF_HERE.to_string()),
            Err(StoreError::Failed(why)) => Err(why),
        }
    }
}

/// The DELETE behind [`DetailSink::delete`]: every append of each run, duplicates included.
pub fn delete_sql(run_ids: &[Uuid]) -> String {
    let ids: Vec<String> = (run_ids.iter())
        .map(|id| sql_str(&id.to_string()))
        .collect();
    format!("DELETE FROM {TABLE} WHERE run_id IN ({})", ids.join(", "))
}

/// The process's Airhouse, through the cameras crate's pooled tenant clients.
struct LiveStore;

fn ensured() -> &'static Mutex<HashSet<Uuid>> {
    static E: OnceLock<Mutex<HashSet<Uuid>>> = OnceLock::new();
    E.get_or_init(Default::default)
}

/// Airhouse is off here, or the workspace has no tenant. Only the broker's own tenant-missing
/// text counts (`BrokerError::TenantNotFound`); an Airhouse admin 404 is a fault, not absence.
pub fn is_no_tenant(e: &AirhouseError) -> bool {
    match e {
        AirhouseError::Disabled => true,
        AirhouseError::Mint(why) => why.starts_with("airhouse tenant for workspace"),
        _ => false,
    }
}

pub(crate) fn store_error(e: AirhouseError) -> StoreError {
    match e {
        AirhouseError::Disabled => StoreError::Disabled,
        e if is_no_tenant(&e) => StoreError::NoAirhouse,
        e => StoreError::Failed(e.to_string()),
    }
}

fn pg_error(e: tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("[{}] {}", db.code().code(), db.message()),
        None => e.to_string(),
    }
}

#[async_trait]
impl DetailStore for LiveStore {
    async fn ensure(&self, workspace_id: Uuid) -> Result<(), StoreError> {
        if ensured()
            .lock()
            .expect("ensured set")
            .contains(&workspace_id)
        {
            return Ok(());
        }
        let admin = cam::connect(
            workspace_id,
            airhouse::UserRole::Admin,
            airhouse::SystemPurpose::AgenticBackground,
            cam::ingest_ttl(),
        )
        .await
        .map_err(store_error)?;
        for ddl in [CREATE_SCHEMA, CREATE_TABLE] {
            admin
                .simple_query(ddl)
                .await
                .map_err(|e| StoreError::Failed(format!("detail DDL: {}", pg_error(e))))?;
        }
        ensured().lock().expect("ensured set").insert(workspace_id);
        Ok(())
    }

    async fn exec(&self, workspace_id: Uuid, sql: &str) -> Result<(), StoreError> {
        let writer = cam::client::tenant_client(
            workspace_id,
            airhouse::UserRole::Writer,
            airhouse::SystemPurpose::AgenticBackground,
            cam::ingest_ttl(),
            cam::client::Pool::Serving,
        )
        .await
        .map_err(store_error)?;
        writer
            .simple_query(sql)
            .await
            .map(|_| ())
            .map_err(|e| StoreError::Failed(format!("detail insert: {}", pg_error(e))))
    }

    async fn query(
        &self,
        workspace_id: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        let reader = cam::client::tenant_client(
            workspace_id,
            airhouse::UserRole::Reader,
            airhouse::SystemPurpose::AgenticBackground,
            cam::read_ttl(),
            cam::client::Pool::Analytics,
        )
        .await
        .map_err(store_error)?;
        let messages = match reader.simple_query(sql).await {
            Ok(m) => m,
            // Nothing was ever written: no table yet is an empty detail.
            Err(e) => {
                let why = pg_error(e);
                return match is_missing_table(&why) {
                    true => Ok(vec![]),
                    false => Err(StoreError::Failed(format!("detail read: {why}"))),
                };
            }
        };
        Ok(messages
            .into_iter()
            .filter_map(|m| match m {
                SimpleQueryMessage::Row(r) => {
                    Some((0..r.len()).map(|i| r.get(i).map(str::to_string)).collect())
                }
                _ => None,
            })
            .collect())
    }
}

pub fn is_missing_table(err: &str) -> bool {
    err.contains("does not exist") && (err.contains("run_detail") || err.contains("oxy_decision"))
}
