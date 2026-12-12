//! The rows the schema and DDL queries return, read by column name. Split
//! from the loader so each stays under the size limit.

use agentic_core::result::TypedValue;
use oxy_shared::errors::OxyError;

use crate::inspector::{Rows, column, text};

/// One column of one table, as the schema queries return it.
#[derive(Debug, PartialEq)]
pub(crate) struct SchemaRecord {
    pub(crate) database_name: Option<String>,
    pub(crate) dataset: String,
    pub(crate) table_name: String,
    pub(crate) column_name: String,
    pub(crate) data_type: String,
    pub(crate) is_partitioning_column: bool,
    pub(crate) description: Option<String>,
}

/// One dataset's DDL, as the DDL queries return it.
#[derive(Debug, PartialEq)]
pub(crate) struct DDLRecord {
    pub(crate) dataset: String,
    pub(crate) ddl: String,
}

// The names each field is read from, in any case: the field's own name and
// the aliases the dialect queries answer with (ClickHouse's `system.columns`
// says `database`, `table`, `name`, `type`, `is_in_partition_key`, `comment`).
const DATASET: &[&str] = &["dataset", "table_schema", "database"];
const TABLE_NAME: &[&str] = &["table_name", "table"];
const COLUMN_NAME: &[&str] = &["column_name", "name"];
const DATA_TYPE: &[&str] = &["data_type", "type"];
const PARTITION: &[&str] = &["is_partitioning_column", "is_in_partition_key"];
const DESCRIPTION: &[&str] = &["description", "column_comment", "comment"];
const DATABASE_NAME: &[&str] = &["database_name"];
const DDL: &[&str] = &["ddl", "create_table_query"];

/// The index of an optional column, ignoring case.
fn optional_column(result: &Rows, names: &[&str]) -> Option<usize> {
    result
        .columns
        .iter()
        .position(|c| names.iter().any(|n| c.eq_ignore_ascii_case(n)))
}

/// An optional text cell: NULL (or no such column) is `None`.
fn optional_text(
    row: &[TypedValue],
    index: Option<usize>,
    what: &str,
) -> Result<Option<String>, OxyError> {
    match index.map(|i| &row[i]) {
        None | Some(TypedValue::Null) => Ok(None),
        Some(cell) => text(cell, what).map(Some),
    }
}

/// The partition flag, as each engine returns a boolean: a bool, a number
/// (nonzero is true), `true`/`false`, or BigQuery's `YES`/`NO`. NULL is an
/// error, as it was.
pub(crate) fn partition_flag(cell: &TypedValue) -> Result<bool, OxyError> {
    match cell {
        TypedValue::Bool(b) => Ok(*b),
        TypedValue::Int32(n) => Ok(*n != 0),
        TypedValue::Int64(n) => Ok(*n != 0),
        TypedValue::Float64(n) => Ok(*n != 0.0),
        TypedValue::Text(s) => match s.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" => Ok(true),
            "no" | "false" => Ok(false),
            _ => Err(OxyError::RuntimeError(format!(
                "Failed to parse schema information: partition flag {s:?} is not \
                 'yes', 'no', 'true' or 'false'"
            ))),
        },
        other => Err(OxyError::RuntimeError(format!(
            "Failed to parse schema information: the partition flag is {other:?}"
        ))),
    }
}

pub(crate) fn schema_records(result: &Rows) -> Result<Vec<SchemaRecord>, OxyError> {
    let dataset = column(result, DATASET)?;
    let table_name = column(result, TABLE_NAME)?;
    let column_name = column(result, COLUMN_NAME)?;
    let data_type = column(result, DATA_TYPE)?;
    let partition = column(result, PARTITION)?;
    let description = optional_column(result, DESCRIPTION);
    let database_name = optional_column(result, DATABASE_NAME);
    result
        .rows
        .iter()
        .map(|r| {
            let row = r;
            Ok(SchemaRecord {
                database_name: optional_text(row, database_name, "database_name")?,
                dataset: text(&row[dataset], "dataset")?,
                table_name: text(&row[table_name], "table_name")?,
                column_name: text(&row[column_name], "column_name")?,
                data_type: text(&row[data_type], "data_type")?,
                is_partitioning_column: partition_flag(&row[partition])?,
                description: optional_text(row, description, "description")?,
            })
        })
        .collect()
}

pub(crate) fn ddl_records(result: &Rows) -> Result<Vec<DDLRecord>, OxyError> {
    let dataset = column(result, DATASET)?;
    let ddl = column(result, DDL)?;
    result
        .rows
        .iter()
        .map(|r| {
            Ok(DDLRecord {
                dataset: text(&r[dataset], "dataset")?,
                ddl: text(&r[ddl], "ddl")?,
            })
        })
        .collect()
}
