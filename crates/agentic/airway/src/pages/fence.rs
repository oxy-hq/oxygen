//! The Airhouse side of a reset or a rewind (pipelines design §5.7, §8.1):
//! raise each touched resource's page fence, and drop a reset's tables.
//!
//! - **The raise.** One Airhouse transaction deletes each named resource's
//!   row of `_aw_fence__<pipeline>` and inserts it again at the new epoch,
//!   with `stage_run` and `stage_seq` NULL (a reset or rewind clears the
//!   `replace` stage owner). A reset also deletes the pipeline's ledger rows
//!   in the same transaction. The rows are DML, so they share a transaction;
//!   the `CREATE … IF NOT EXISTS` statements run before it, each a commit of
//!   its own, as `load_page` runs its DDL (phase 2a: DDL that commits beside
//!   other commits can crash DuckLake).
//! - **The fence never goes down.** The transaction reads each row first and
//!   writes `max(row, target)`. [`PipelineFence::raise`] returns what it
//!   wrote, and the caller saves exactly that epoch on the Postgres row, so
//!   after a control task the two agree even if an earlier attempt raised the
//!   fence and crashed before its Postgres commit.
//! - **The fence table is created, never dropped.** A raise before any page
//!   ran creates it, so a stale page that starts later reads the raised row
//!   instead of epoch 0. Its DDL is Airway's (`page.rs`,
//!   `build_page_tables`): same columns, same types, so whichever side runs
//!   `CREATE TABLE IF NOT EXISTS` first, the other finds the same table.
//! - **The drop** (reset only) is Airway's `drop_tables`, in its own
//!   transaction after the raise: the raised fence already refuses every page
//!   of the old epoch, so nothing lands between the two (the order rule of
//!   §5.7). It runs with `with_metadata_in_dataset(true)`, like the loader, so
//!   the manifest and watermark rows it deletes are the dataset schema's.
//!
//! A conflict (DuckLake's "Transaction conflict", say with a page of another
//! resource that overlapped) re-runs the whole transaction, reads included,
//! up to [`MAX_ATTEMPTS`] times.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use airway::connector::destinations::airhouse::{
    AirhouseDestination, LEDGER_TABLE, fence_table_name,
};
use airway::destination::Destination as _;
use async_trait::async_trait;
use tokio_postgres::{Client, SimpleQueryMessage};

use crate::destination_factory::{AirwayCredentialProvider, CredentialProvider};

/// How many times a raise is tried when DuckLake refuses it as a conflict.
pub const MAX_ATTEMPTS: u32 = 8;

/// One resource's fence, raised to `epoch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FenceRaise {
    pub resource: String,
    pub epoch: i64,
}

/// The control task's Airhouse port. `Err` is the destination's message.
#[async_trait]
pub trait PipelineFence: Send + Sync {
    /// Raise each resource's fence row of `pipeline` to at least its epoch,
    /// clearing the stage owner; with `clear_ledger`, also delete the
    /// pipeline's ledger rows. Returns the epoch written per resource.
    async fn raise(
        &self,
        pipeline: &str,
        raises: &[FenceRaise],
        clear_ledger: bool,
    ) -> Result<BTreeMap<String, i64>, String>;

    /// Drop `tables` (names in the dataset schema), with their `_raw`
    /// buffers and metadata rows.
    async fn drop_tables(&self, tables: &[String]) -> Result<(), String>;
}

/// [`PipelineFence`] on the app's Airhouse schema, as the app's pipeline
/// loader (the same credential as `super::loader::AirhouseLoader`).
pub struct AirhouseFence {
    dataset: String,
    provider: Arc<dyn CredentialProvider>,
}

impl AirhouseFence {
    pub fn new(dataset: &str, provider: Arc<dyn CredentialProvider>) -> Self {
        Self {
            dataset: dataset.to_string(),
            provider,
        }
    }

    async fn connect(&self) -> Result<Client, String> {
        connect(self.provider.as_ref()).await
    }
}

/// A connection to Airhouse on `provider`'s credential, its driver task
/// spawned with the caller's hub.
pub(crate) async fn connect(provider: &dyn CredentialProvider) -> Result<Client, String> {
    let dsn = provider.connection_string().await?;
    let (dsn, tls) = airway::pg_tls::prepare(&dsn)?;
    let (client, connection) = tokio_postgres::connect(&dsn, tls)
        .await
        .map_err(|e| format!("connect to Airhouse: {}", db_message(&e)))?;
    agentic_core::hub_task::spawn_with_hub(async move {
        let _ = connection.await;
    });
    Ok(client)
}

/// A Postgres error with the server's message, which carries DuckLake's
/// "Transaction conflict".
fn db_message(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("{e}: {}", db.message()),
        None => e.to_string(),
    }
}

pub(crate) async fn exec(c: &Client, sql: &str) -> Result<(), String> {
    c.batch_execute(sql).await.map_err(|e| db_message(&e))
}

pub(crate) async fn rows(c: &Client, sql: &str) -> Result<Vec<Vec<Option<String>>>, String> {
    let mut out = Vec::new();
    for m in c.simple_query(sql).await.map_err(|e| db_message(&e))? {
        if let SimpleQueryMessage::Row(r) = m {
            out.push((0..r.len()).map(|i| r.get(i).map(str::to_string)).collect());
        }
    }
    Ok(out)
}

pub(crate) fn is_conflict(message: &str) -> bool {
    message.to_ascii_lowercase().contains("conflict")
}

/// `"name"`, with any `"` doubled.
pub(crate) fn qid(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// `'text'`, with any `'` doubled.
pub(crate) fn lit(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The statements of a raise, in order: the DDL (each its own commit), then
/// the transaction's reads and writes. Pure, so the SQL is pinned by tests.
pub(crate) struct RaiseSql {
    pub ddl: Vec<String>,
    pub read: String,
    pub ledger_exists: String,
}

pub(crate) fn raise_sql(dataset: &str, pipeline: &str, raises: &[FenceRaise]) -> RaiseSql {
    let fence = format!("{}.{}", qid(dataset), qid(&fence_table_name(pipeline)));
    let names: Vec<String> = raises.iter().map(|r| lit(&r.resource)).collect();
    RaiseSql {
        ddl: vec![
            format!("CREATE SCHEMA IF NOT EXISTS {}", qid(dataset)),
            format!(
                "CREATE TABLE IF NOT EXISTS {fence} \
                 (\"resource\" TEXT, \"epoch\" BIGINT, \"stage_run\" TEXT, \"stage_seq\" BIGINT)"
            ),
        ],
        read: format!(
            "SELECT \"resource\", CAST(max(\"epoch\") AS VARCHAR) FROM {fence} \
             WHERE \"resource\" IN ({}) GROUP BY \"resource\"",
            names.join(", ")
        ),
        ledger_exists: format!(
            "SELECT CAST(count(*) AS VARCHAR) FROM information_schema.tables \
             WHERE table_schema = {} AND table_name = {}",
            lit(dataset),
            lit(LEDGER_TABLE)
        ),
    }
}

/// The writes of a raise: delete then insert every named row, at
/// `written`; with `ledger`, the pipeline's ledger rows too.
pub(crate) fn write_sql(
    dataset: &str,
    pipeline: &str,
    written: &BTreeMap<String, i64>,
    ledger: bool,
) -> Vec<String> {
    let fence = format!("{}.{}", qid(dataset), qid(&fence_table_name(pipeline)));
    let names: Vec<String> = written.keys().map(|r| lit(r)).collect();
    let values: Vec<String> = written
        .iter()
        .map(|(r, e)| format!("({}, {e}, NULL, NULL)", lit(r)))
        .collect();
    let mut out = vec![
        format!(
            "DELETE FROM {fence} WHERE \"resource\" IN ({})",
            names.join(", ")
        ),
        format!("INSERT INTO {fence} VALUES {}", values.join(", ")),
    ];
    if ledger {
        out.push(format!(
            "DELETE FROM {}.{} WHERE \"pipeline\" = {}",
            qid(dataset),
            qid(LEDGER_TABLE),
            lit(pipeline)
        ));
    }
    out
}

/// What each resource's row is raised to: the target, or the row if it is
/// already higher (the fence never goes down).
pub(crate) fn raised_epochs(
    raises: &[FenceRaise],
    current: &BTreeMap<String, i64>,
) -> BTreeMap<String, i64> {
    raises
        .iter()
        .map(|r| {
            let now = current.get(&r.resource).copied().unwrap_or(0);
            (r.resource.clone(), r.epoch.max(now))
        })
        .collect()
}

impl AirhouseFence {
    /// One attempt of the raise's transaction.
    async fn raise_once(
        &self,
        c: &Client,
        pipeline: &str,
        raises: &[FenceRaise],
        clear_ledger: bool,
    ) -> Result<BTreeMap<String, i64>, String> {
        let sql = raise_sql(&self.dataset, pipeline, raises);
        let ledger = clear_ledger
            && rows(c, &sql.ledger_exists)
                .await?
                .first()
                .and_then(|r| r.first().cloned().flatten())
                .is_some_and(|n| n != "0");
        exec(c, "BEGIN TRANSACTION").await?;
        let body = async {
            let mut current = BTreeMap::new();
            for row in rows(c, &sql.read).await? {
                if let (Some(Some(r)), Some(Some(e))) = (row.first(), row.get(1)) {
                    current.insert(r.clone(), e.trim().parse::<i64>().unwrap_or(0));
                }
            }
            let written = raised_epochs(raises, &current);
            for stmt in write_sql(&self.dataset, pipeline, &written, ledger) {
                exec(c, &stmt).await?;
            }
            exec(c, "COMMIT").await?;
            Ok::<_, String>(written)
        }
        .await;
        if body.is_err() {
            let _ = exec(c, "ROLLBACK").await;
        }
        body
    }
}

#[async_trait]
impl PipelineFence for AirhouseFence {
    async fn raise(
        &self,
        pipeline: &str,
        raises: &[FenceRaise],
        clear_ledger: bool,
    ) -> Result<BTreeMap<String, i64>, String> {
        if raises.is_empty() {
            return Ok(BTreeMap::new());
        }
        let c = self.connect().await?;
        for stmt in raise_sql(&self.dataset, pipeline, raises).ddl {
            exec(&c, &stmt).await?;
        }
        let mut attempt = 1;
        loop {
            match self.raise_once(&c, pipeline, raises, clear_ledger).await {
                Err(e) if is_conflict(&e) && attempt < MAX_ATTEMPTS => {
                    tokio::time::sleep(Duration::from_millis(50 * u64::from(attempt))).await;
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    async fn drop_tables(&self, tables: &[String]) -> Result<(), String> {
        if tables.is_empty() {
            return Ok(());
        }
        let dsn = self.provider.connection_string().await?;
        let destination = AirhouseDestination::new(&dsn, &self.dataset)
            .with_metadata_in_dataset(true)
            .with_credential_provider(Arc::new(AirwayCredentialProvider(self.provider.clone())));
        destination
            .drop_tables(tables)
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
#[path = "fence_tests.rs"]
mod tests;
