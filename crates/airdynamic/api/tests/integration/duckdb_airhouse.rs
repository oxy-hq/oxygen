//! An in-process DuckDB standing in for the workspace's Airhouse behind [`AirhouseSql`]: one
//! in-memory database, one connection behind a `Mutex`, so statements run one at a time.
//!
//! It casts nothing: every cell must already be text or `NULL`, as the store's SQL casts each
//! column to `VARCHAR` itself, so a cell of any other type is an error here, not a silent
//! conversion a pgwire Airhouse would not make. Its session runs in a non-UTC zone, so a
//! timestamp literal that leans on the session zone reads back shifted.

use async_trait::async_trait;
use duckdb::types::ValueRef;
use oxy_api_airdynamic::store::ddl::DDL;
use oxy_api_airdynamic::{AirhouseSql, StoreError};
use std::sync::Mutex;
use uuid::Uuid;

/// The zone the stand-in's session runs in: never UTC, so a zone shift shows.
pub const SESSION_ZONE: &str = "America/New_York";

pub struct DuckDbAirhouse {
    conn: Mutex<duckdb::Connection>,
}

fn failed(e: duckdb::Error) -> StoreError {
    StoreError::Failed(e.to_string())
}

fn cell(v: ValueRef<'_>) -> Result<Option<String>, StoreError> {
    match v {
        ValueRef::Null => Ok(None),
        ValueRef::Text(t) => Ok(Some(String::from_utf8_lossy(t).into_owned())),
        other => Err(StoreError::Failed(format!(
            "a {:?} cell: the store's SQL must cast every column to VARCHAR",
            other.data_type()
        ))),
    }
}

impl DuckDbAirhouse {
    pub fn new() -> Self {
        let conn = duckdb::Connection::open_in_memory().expect("in-memory duckdb");
        conn.execute_batch(&format!("SET TimeZone = '{SESSION_ZONE}'"))
            .expect("set the session zone");
        Self {
            conn: Mutex::new(conn),
        }
    }

    pub fn exec_now(&self, sql: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().expect("duckdb connection");
        conn.execute_batch(sql).map_err(failed)
    }

    pub fn query_now(&self, sql: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        let conn = self.conn.lock().expect("duckdb connection");
        let mut stmt = conn.prepare(sql).map_err(failed)?;
        let mut rows = stmt.query([]).map_err(failed)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().map_err(failed)? {
            let n = row.as_ref().column_count();
            let cells = (0..n)
                .map(|i| cell(row.get_ref(i).map_err(failed)?))
                .collect::<Result<Vec<_>, _>>()?;
            out.push(cells);
        }
        Ok(out)
    }
}

#[async_trait]
impl AirhouseSql for DuckDbAirhouse {
    async fn ensure(&self, _ws: Uuid) -> Result<(), StoreError> {
        DDL.iter().try_for_each(|ddl| self.exec_now(ddl))
    }

    async fn exec(&self, _ws: Uuid, sql: &str) -> Result<(), StoreError> {
        self.exec_now(sql)
    }

    async fn query(&self, _ws: Uuid, sql: &str) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        self.query_now(sql)
    }

    /// As `LiveAirhouse`'s: a table (or the schema) not created yet reads as no rows.
    async fn query_routes(
        &self,
        _ws: Uuid,
        sql: &str,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        match self.query_now(sql) {
            Err(StoreError::Failed(why))
                if oxy_shared::ducklake_sql::is_missing_table(&why, "oxy_airdynamic") =>
            {
                Ok(vec![])
            }
            other => other,
        }
    }
}
