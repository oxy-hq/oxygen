//! The Airhouse schema: fetched on first use, then kept for the connection's
//! life.
//!
//! [`AirhouseConnector::new`](super::AirhouseConnector::new) used to read
//! `information_schema.columns` and detect join keys before it returned, so
//! every new connection paid for the whole catalog — a pooled one per pool
//! slot and per credential rotation, a preview's exclusive one per checkout —
//! though a plain query never looks at it. On a tenant with 103k columns that
//! was enough to run staging out of memory. Now the read happens only when a
//! consumer asks for the schema ([`DatabaseConnector::prepare_schema`]: the
//! analytics agent's `list_tables` / `describe_table`, the schema browser),
//! once per connection.
//!
//! A failed read fails only the caller that wanted the schema, and is not
//! remembered as the answer: the next `prepare_schema` tries again, so one
//! transient failure does not poison a pooled connection for its whole life.
//! [`LazySchema::get`] never answers an empty schema it did not read — an
//! empty schema tells an agent the tables do not exist.
//!
//! [`DatabaseConnector::prepare_schema`]: crate::DatabaseConnector::prepare_schema

use std::collections::HashMap;
use std::sync::Mutex as StdMutex;

use tokio::sync::{Mutex, OnceCell};
use tokio_postgres::{Client, SimpleQueryMessage};

use super::{format_pg_error, quote_ident};
use crate::join_keys::detect_join_keys;
use crate::{ConnectorError, SchemaColumnInfo, SchemaInfo, SchemaTableInfo};

/// What [`LazySchema::get`] answers before any `prepare_schema` has run.
pub(super) const NOT_PREPARED: &str =
    "schema not prepared: call prepare_schema() before introspect_schema()";

/// One connection's schema, read at most once successfully.
#[derive(Default)]
pub(super) struct LazySchema {
    /// Set by the first successful [`Self::prepare`]; never unset.
    cell: OnceCell<SchemaInfo>,
    /// The last failed read's message, so [`Self::get`] can say why there is
    /// no schema. A fallback for an empty `cell`, never a veto over a full one.
    last_error: StdMutex<Option<String>>,
}

impl LazySchema {
    /// Read the schema over `client` unless it has been read already.
    ///
    /// Concurrent callers wait on one read rather than each running their own.
    pub(super) async fn prepare(&self, client: &Mutex<Client>) -> Result<(), ConnectorError> {
        match self.cell.get_or_try_init(|| fetch_schema(client)).await {
            Ok(_) => Ok(()),
            Err(e) => {
                *self.last_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.to_string());
                Err(e)
            }
        }
    }

    /// The schema [`Self::prepare`] read, or the reason there is none.
    pub(super) fn get(&self) -> Result<SchemaInfo, ConnectorError> {
        if let Some(info) = self.cell.get() {
            return Ok(info.clone());
        }
        let last = self
            .last_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        Err(ConnectorError::ConnectionError(
            last.unwrap_or_else(|| NOT_PREPARED.to_string()),
        ))
    }
}

/// Query `information_schema.columns` via the simple query protocol and build a
/// [`SchemaInfo`]. Filters out internal DuckLake / pg_catalog tables, our own
/// `_agentic_%` temp tables, and custom apps' non-production sibling schemas
/// (`oxy_shared::app_schema`).
///
/// Holds the connection's lock only for the query itself: the connection may
/// be pooled, and the parse and join-key detection need no server.
async fn fetch_schema(client: &Mutex<Client>) -> Result<SchemaInfo, ConnectorError> {
    let schema_sql = "\
        SELECT table_schema, table_name, column_name, data_type \
        FROM information_schema.columns \
        WHERE table_schema NOT IN ('information_schema', 'pg_catalog', 'pg_toast', 'ducklake') \
          AND table_name NOT LIKE 'ducklake_%' \
          AND table_name NOT LIKE '_agentic_%' \
          AND table_name NOT LIKE 'airhouse_%' \
        ORDER BY table_schema, table_name, ordinal_position";

    let messages = client
        .lock()
        .await
        .simple_query(schema_sql)
        .await
        .map_err(|e| {
            ConnectorError::ConnectionError(format!(
                "airhouse schema introspection failed: {}",
                format_pg_error(&e)
            ))
        })?;

    let mut map: HashMap<String, Vec<SchemaColumnInfo>> = HashMap::new();
    for msg in &messages {
        let SimpleQueryMessage::Row(row) = msg else {
            continue;
        };
        let table = match row.get("table_name") {
            Some(s) => s.to_string(),
            None => continue,
        };
        // airhouse (DuckLake) has no implicit search_path to the
        // dataset, so an unqualified `SELECT * FROM orders` errors.
        // Qualify every table as `"schema"."table"` here so every
        // consumer (IDE table click, SQL editor, agents) gets a
        // runnable reference. Quoting both parts also disambiguates
        // same-named tables across schemas (previously collided on the
        // bare-name map key).
        let schema = match row.get("table_schema") {
            Some(s) => s.to_string(),
            None => continue,
        };
        // A custom app's non-production sibling (`app_<writer>__staging`)
        // never lists beside production's schemas: not to the analytics agent,
        // not in the IDE's schema tree, not to a semantic-model builder.
        if oxy_shared::app_schema::is_environment_schema(&schema) {
            continue;
        }
        let qualified = format!("{}.{}", quote_ident(&schema), quote_ident(&table));
        let column = match row.get("column_name") {
            Some(s) => s.to_string(),
            None => continue,
        };
        let data_type = row.get("data_type").unwrap_or_default().to_string();
        map.entry(qualified).or_default().push(SchemaColumnInfo {
            name: column,
            data_type,
            min: None,
            max: None,
            sample_values: vec![],
        });
    }

    let tables: Vec<SchemaTableInfo> = map
        .into_iter()
        .map(|(name, columns)| SchemaTableInfo { name, columns })
        .collect();

    let join_keys = detect_join_keys(&tables);
    Ok(SchemaInfo { tables, join_keys })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing read yet must be an error, never "no tables": an agent told the
    /// warehouse is empty stops looking.
    #[test]
    fn an_unprepared_schema_is_an_error_not_an_empty_schema() {
        let err = LazySchema::default()
            .get()
            .expect_err("an unprepared schema must not answer");
        assert!(err.to_string().contains(NOT_PREPARED), "got {err}");
    }

    /// The last failure explains an empty cell…
    #[test]
    fn a_failed_read_is_what_get_reports() {
        let schema = LazySchema::default();
        *schema.last_error.lock().unwrap() =
            Some("airhouse schema introspection failed: permission denied".to_string());
        let err = schema.get().expect_err("a failed read must not answer");
        assert!(err.to_string().contains("permission denied"), "got {err}");
    }

    /// …but never outlives a read that succeeded after it.
    #[test]
    fn a_read_schema_wins_over_a_recorded_error() {
        let schema = LazySchema::default();
        *schema.last_error.lock().unwrap() = Some("transient".to_string());
        schema.cell.set(SchemaInfo::default()).unwrap();
        assert!(
            schema
                .get()
                .expect("a read schema answers")
                .tables
                .is_empty()
        );
    }
}
