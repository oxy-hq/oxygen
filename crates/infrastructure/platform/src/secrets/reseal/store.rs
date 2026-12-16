//! The re-seal's reads and compare-and-swap writes against Postgres.
//!
//! Every table and column name comes from [`super::columns::COLUMNS`], so the
//! SQL built here is fixed text; the values are bound parameters.

use oxy_shared::errors::OxyError;
use sea_orm::{ConnectionTrait, DatabaseBackend, QueryResult, Statement, Value};
use uuid::Uuid;

use super::Store;
use super::columns::{Column, Framing};
use super::decide::{Resealed, Stored};

pub(super) struct Postgres<'a, C>(pub &'a C);

fn db_error(column: &Column, what: &str, e: impl std::fmt::Display) -> OxyError {
    OxyError::DBError(format!("re-seal {}: {what}: {e}", column.name()))
}

fn is_text(column: &Column) -> bool {
    matches!(column.framing, Framing::WorkspaceSecret)
}

fn is_versioned(column: &Column) -> bool {
    matches!(column.framing, Framing::OrgSecret)
}

/// A stored value as its column's type: `TEXT` for a workspace secret.
fn value_of(column: &Column, bytes: &[u8]) -> Result<Value, OxyError> {
    if !is_text(column) {
        return Ok(bytes.to_vec().into());
    }
    String::from_utf8(bytes.to_vec())
        .map(Value::from)
        .map_err(|e| db_error(column, "a workspace secret that is not text", e))
}

pub(super) fn page_sql(column: &Column) -> String {
    let Column {
        table,
        column: col,
        key,
        scope,
        ..
    } = column;
    let mut select = format!("SELECT {key} AS id, {col} AS v, {scope} AS scope");
    if let Some(label) = column.label {
        select.push_str(&format!(", {label} AS label"));
    }
    if is_versioned(column) {
        select.push_str(", key_version");
    }
    format!(
        "{select} FROM {table} WHERE {col} IS NOT NULL AND ($1::uuid IS NULL OR {key} > $1::uuid) \
         ORDER BY {key} LIMIT $2"
    )
}

/// The update and its parameters: the new value, only where the row still
/// holds the old one and the ids and name it is bound to.
pub(super) fn swap_statement(
    column: &Column,
    row: &Stored,
    new: &Resealed,
) -> Result<(String, Vec<Value>), OxyError> {
    let Column {
        table,
        column: col,
        key,
        scope,
        ..
    } = column;
    let mut values = vec![
        value_of(column, &new.value)?,
        row.id.into(),
        value_of(column, &row.value)?,
        row.scope.into(),
    ];
    let mut set = format!("UPDATE {table} SET {col} = $1");
    let mut matches = format!(" WHERE {key} = $2 AND {col} = $3 AND {scope} = $4");
    if let Some(label) = column.label {
        values.push(row.label.clone().unwrap_or_default().into());
        matches.push_str(&format!(" AND {label} = ${}", values.len()));
    }
    if is_versioned(column) {
        let (Some(old), Some(new)) = (row.version, new.version) else {
            return Err(db_error(
                column,
                "swap",
                "an org secret without a key_version",
            ));
        };
        values.push(new.into());
        set.push_str(&format!(", key_version = ${}", values.len()));
        values.push(old.into());
        matches.push_str(&format!(" AND key_version = ${}", values.len()));
    }
    Ok((format!("{set}{matches}"), values))
}

fn read_row(column: &Column, row: &QueryResult) -> Result<Stored, sea_orm::DbErr> {
    let value = if is_text(column) {
        row.try_get::<String>("", "v")?.into_bytes()
    } else {
        row.try_get::<Vec<u8>>("", "v")?
    };
    Ok(Stored {
        id: row.try_get("", "id")?,
        value,
        scope: row.try_get("", "scope")?,
        label: match column.label {
            Some(_) => Some(row.try_get("", "label")?),
            None => None,
        },
        version: if is_versioned(column) {
            Some(row.try_get("", "key_version")?)
        } else {
            None
        },
    })
}

impl<C: ConnectionTrait> Store for Postgres<'_, C> {
    async fn table_exists(&self, table: &str) -> Result<bool, OxyError> {
        let row = self
            .0
            .query_one_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                "SELECT to_regclass($1) IS NOT NULL AS present",
                [table.into()],
            ))
            .await
            .map_err(|e| OxyError::DBError(format!("re-seal: look up table {table}: {e}")))?;
        match row {
            Some(r) => r
                .try_get::<bool>("", "present")
                .map_err(|e| OxyError::DBError(format!("re-seal: look up table {table}: {e}"))),
            None => Ok(false),
        }
    }

    async fn page(
        &self,
        column: &Column,
        after: Option<Uuid>,
        limit: u32,
    ) -> Result<Vec<Stored>, OxyError> {
        let rows = self
            .0
            .query_all_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                page_sql(column),
                [after.into(), i64::from(limit).into()],
            ))
            .await
            .map_err(|e| db_error(column, "read", e))?;
        rows.iter()
            .map(|row| read_row(column, row).map_err(|e| db_error(column, "read a row", e)))
            .collect()
    }

    async fn swap(&self, column: &Column, row: &Stored, new: &Resealed) -> Result<bool, OxyError> {
        let (sql, values) = swap_statement(column, row, new)?;
        let done = self
            .0
            .execute_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql,
                values,
            ))
            .await
            .map_err(|e| db_error(column, "write", e))?;
        Ok(done.rows_affected() == 1)
    }
}
