//! The engine's [`AirhouseStore`] over the workspace's Airhouse, schema `oxy_airdynamic`
//! (design §10.2): every org fact a run writes or reads.
//!
//! [`LiveAirhouseStore`] builds SQL text and hands it to an [`AirhouseSql`], the seam between
//! the store and a database. [`LiveAirhouse`] is the production one, over the shared Airhouse
//! tenant clients; the tests stand an in-process DuckDB in for it.
//!
//! **Airhouse rules every statement here keeps.** Tables are keyless (DuckLake has no indexes,
//! primary keys or unique constraints), so [`ddl::DDL`] declares none. Each statement is one
//! `simple_query` with its values embedded as literals ([`sql`]): no `SET`, no temp table and
//! no open transaction, since Airhouse reads share a pool.
//!
//! **Writes are plain appends.** `append` inserts every row under the run's `run_id` and
//! `commit` adds the `run_commits` marker; neither reads first. A re-append is harmless because
//! every reader collapses one run's repeated rows per logical key, and sees only runs with a
//! marker. Every write time is [`RunRef::written_at_us`]: the store reads no clock.
//!
//! **Non-finite floats write `NULL`** (NaN and infinity never cross the wire), so a reader
//! restores the value from the row's other columns. The non-optional `f64` columns where that
//! happens, and what a reader puts back:
//! - `observations.lo` / `hi`: an infinite bound, `-inf` for `lo` and `+inf` for `hi`, whatever
//!   the row's `censor_kind` (`right` and `unsettled`: `hi`; `left`: `lo`; `missing`: both);
//! - `scores.log_score`: `-inf` where `zero_mass` is true (the only non-finite log score);
//! - every other non-optional `f64` (`state_values.value`, `decisions.taken`, the quantiles, a
//!   score's `residual`, `point`, `y_ref`, the levels' `level` and `value`) is not expected
//!   to be non-finite from the engine, so a reader treats a `NULL` there as a fault to refuse,
//!   never a value to guess (except on a retraction, below).
//!
//! An optional `f64` column's `NULL` is `None`.
//!
//! **A retraction's metrics are `NULL`** (a `closed` score row, design §10.2): `informative`,
//! `residual`, `pit_z`, `log_score`, `pit_u`, `point`, `value_weight` and `y_ref`. A reader
//! maps them back to the batch's placeholders: `residual`, `point` and `y_ref` `0.0`,
//! `informative` `false`, and the optional ones `None`. (No port read returns a score's
//! metrics; the read routes, `crate::read`, aggregate them and drop a prediction whose
//! winning score is a retraction, so they never read those `NULL`s.)
//!
//! **Reads** (`reads`, `read_committed`) see committed runs only and dedupe per design §10.2,
//! one or more `SELECT`s each, after `ensure`. A statement failing on its data (SQLSTATE class
//! 22 or 23) is [`StoreError::Refused`]; anything else is retried as unavailable.

pub mod ddl;
mod live;
mod read_committed;
mod reads;
pub mod sql;

pub(crate) use reads::{Keyed, Row, SCORE_WINNER, Scope, in_list, parse_all, txt, us};
mod write;

pub use live::LiveAirhouse;

use async_trait::async_trait;
use oxy_airdynamic::batch::{DecisionBatch, PredictionBatch, StateBatch};
use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::store::{
    AirhouseStore, CommitInfo, DecisionKey, Prior, ReadScope, RunRef, StateQuery, SupportBins,
};
use oxy_airdynamic::rows::RunRows;
use oxy_airdynamic_wire::codes::WorldKind;
use std::sync::Arc;
use uuid::Uuid;

/// SQL rows per `INSERT` statement.
pub const CHUNK_ROWS: usize = 1000;

/// What a workspace without an Airhouse answers.
pub const NO_AIRHOUSE: &str = "no Airhouse";

/// Why an [`AirhouseSql`] call did not return.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The workspace has no Airhouse tenant, or Airhouse is off in this process.
    NoAirhouse,
    /// A statement failed on its data (SQLSTATE class 22, a data exception, or 23, an
    /// integrity violation): the same statement fails the same way on every retry.
    Refused(String),
    /// Anything else: a connection, a mint or a statement failed.
    Failed(String),
}

impl From<StoreError> for PortError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::NoAirhouse => PortError::Refused(NO_AIRHOUSE.to_string()),
            StoreError::Refused(why) => PortError::Refused(why),
            StoreError::Failed(why) => PortError::Unavailable(why),
        }
    }
}

/// The database under the store: single statements, each cell read back as text.
///
/// Every `SELECT` the store sends casts each column to `VARCHAR` itself (`CAST(x AS VARCHAR)`,
/// `CAST(epoch_us(ts) AS VARCHAR)`), so an implementation returns cells as they come and casts
/// nothing: a pgwire Airhouse and an in-process DuckDB then answer the same text.
#[async_trait]
pub trait AirhouseSql: Send + Sync {
    /// Schema `oxy_airdynamic` and its tables exist ([`ddl::DDL`], as Airhouse `Admin`).
    async fn ensure(&self, ws: Uuid) -> Result<(), StoreError>;
    /// One write statement, as `Writer` on the serving pool.
    async fn exec(&self, ws: Uuid, sql: &str) -> Result<(), StoreError>;
    /// One `SELECT` for the store, on the writer's connection pool, so a run reads back what it
    /// just wrote rather than a pooled reader's older snapshot. A missing table is an error:
    /// a store read runs [`AirhouseSql::ensure`] first.
    async fn query(&self, ws: Uuid, sql: &str) -> Result<Vec<Vec<Option<String>>>, StoreError>;
    /// One `SELECT` for the HTTP read routes, as `Reader` on the analytics pool. A table not
    /// created yet reads as no rows.
    async fn query_routes(
        &self,
        ws: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError>;
}

/// The production [`AirhouseStore`].
pub struct LiveAirhouseStore {
    sql: Arc<dyn AirhouseSql>,
}

impl LiveAirhouseStore {
    pub fn new(sql: Arc<dyn AirhouseSql>) -> Self {
        Self { sql }
    }

    /// Appends one producer model's support bins under `run`, as the support task does (the
    /// row layout is in `write/support.rs`); [`AirhouseStore::commit`] makes them visible. The
    /// put's `fitted_at` is the run's write time. Refused, with nothing sent, when the bins are
    /// out of shape.
    pub async fn append_support(&self, run: &RunRef, bins: &SupportBins) -> Result<(), PortError> {
        let statements = write::support_statements(run, bins)?;
        self.run(run.workspace_id, &statements).await
    }

    fn reader(&self, ws: Uuid) -> reads::Reader<'_> {
        reads::Reader {
            sql: &*self.sql,
            ws,
        }
    }

    /// Runs `statements` in order after the workspace's DDL, stopping at the first failure.
    async fn run(&self, ws: Uuid, statements: &[String]) -> Result<(), PortError> {
        self.sql.ensure(ws).await?;
        for sql in statements {
            self.sql.exec(ws, sql).await?;
        }
        Ok(())
    }
}

#[async_trait]
impl AirhouseStore for LiveAirhouseStore {
    async fn committed(&self, s: &ReadScope) -> Result<Prior, PortError> {
        read_committed::committed(&self.reader(s.workspace_id), s).await
    }

    async fn state_at(&self, q: &StateQuery) -> Result<StateBatch, PortError> {
        reads::state_at(&self.reader(q.workspace_id), q).await
    }

    async fn support(
        &self,
        workspace_id: Uuid,
        world: &str,
        producers: &[Arc<str>],
    ) -> Result<Vec<SupportBins>, PortError> {
        reads::support(&self.reader(workspace_id), world, producers).await
    }

    async fn predictions_by_id(
        &self,
        workspace_id: Uuid,
        world: &str,
        ids: &[[u8; 16]],
    ) -> Result<Vec<PredictionBatch>, PortError> {
        reads::predictions_by_id(&self.reader(workspace_id), world, ids).await
    }

    async fn decisions_by_key(
        &self,
        workspace_id: Uuid,
        world: &str,
        world_kind: WorldKind,
        keys: &[DecisionKey],
    ) -> Result<DecisionBatch, PortError> {
        let scope = reads::Scope {
            world,
            kind: Some(world_kind),
        };
        reads::decisions_by_key(&self.reader(workspace_id), &scope, keys).await
    }

    async fn append(&self, run: &RunRef, rows: &RunRows<'_>) -> Result<(), PortError> {
        let statements = write::append_statements(run, rows)?;
        if statements.is_empty() {
            return Ok(());
        }
        self.run(run.workspace_id, &statements).await
    }

    async fn commit(&self, run: &RunRef, c: &CommitInfo) -> Result<(), PortError> {
        let marker = write::commit_statement(run, c)?;
        self.run(run.workspace_id, &[marker]).await
    }
}
