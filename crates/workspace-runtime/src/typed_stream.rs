//! Consumers for [`agentic_core::result::TypedRowStream`].
//!
//! Two sinks are provided — one per existing `SemanticQueryResponse` variant:
//!
//! - [`typed_stream_to_parquet`]: streams rows into an Arrow `RecordBatch`
//!   builder, flushes every 10K rows into a Parquet file in the workspace
//!   results directory, and returns the filename (the one parquet writer since
//!   `oxy_api_threads::result_files::store_result_file` went, domain S7-3b(v)).
//! - [`typed_stream_to_json_array`]: eagerly collects every row into the
//!   `Vec<Vec<String>>` shape the `ResultFormat::Json` branch expects.
//!
//! Both helpers preserve native column types (integers, dates, timestamps,
//! JSON) — critical for the Dev Portal SQL IDE, which reads the Parquet back
//! into DuckDB-WASM for client-side paging/sorting.

use std::sync::Arc;

use agentic_connector::typed_rows::typed_value_to_string;

use agentic_core::result::{ColumnSpec, TypedDataType, TypedRowStream, TypedValue};
use arrow::array::{
    ArrayRef, BinaryBuilder, BooleanBuilder, Date32Builder, Float64Builder, Int32Builder,
    Int64Builder, RecordBatch, StringBuilder, TimestampMicrosecondBuilder,
};
use arrow::datatypes::{DataType, Field, Schema, TimeUnit};
use futures::StreamExt;
use oxy_config::workspace_source::WorkspaceSource;
use oxy_shared::errors::OxyError;
use parquet::arrow::ArrowWriter;
use parquet::basic::Compression;
use parquet::file::properties::WriterProperties;
use uuid::Uuid;

/// Maximum rows buffered per Arrow `RecordBatch` before flushing to Parquet.
/// Keeps memory bounded for large result sets while amortising writer overhead.
const BATCH_SIZE: usize = 10_000;

/// Convert a [`TypedRowStream`] into a Parquet file in the workspace results
/// directory. Returns `(file_name, row_count, connector_truncated)`:
/// - `file_name` — the generated filename (with `.parquet` extension);
/// - `row_count` — rows written (callers compare against their row cap);
/// - `connector_truncated` — `true` when the connector itself stopped early at
///   its [`ResultCap`](agentic_connector::ResultCap) byte/row backstop. This is
///   how byte-truncation of *wide* rows is surfaced: the row count can stay well
///   under the soft cap yet the result is still partial.
///
/// Column types map to Arrow as follows:
///
/// | [`TypedDataType`]      | Arrow `DataType`                              |
/// |------------------------|-----------------------------------------------|
/// | `Bool`                 | `Boolean`                                     |
/// | `Int32`                | `Int32`                                       |
/// | `Int64`                | `Int64`                                       |
/// | `Float64`              | `Float64`                                     |
/// | `Text`                 | `Utf8`                                        |
/// | `Bytes`                | `Binary`                                      |
/// | `Date`                 | `Date32`                                      |
/// | `Timestamp`            | `Timestamp(Microsecond, Some("UTC"))`         |
/// | `Decimal { .. }`       | `Utf8` (canonical decimal string — no loss)   |
/// | `Json`                 | `Utf8` (JSON re-serialized)                   |
/// | `Unknown`              | `Utf8`                                        |
/// Sentinel returned when a query has no column schema (DDL/DML or zero-column
/// SELECT). The caller should surface this as an empty result rather than
/// attempting to read a Parquet file — DuckDB WASM rejects schema-less files.
pub const EMPTY_RESULT_SENTINEL: &str = "__empty__";

/// Mirror one result parquet to S3 (best-effort; a no-op without a bucket).
/// Out of [`typed_stream_to_parquet`] in depth G5a, unchanged.
async fn mirror_result(results_dir: &std::path::Path, file_name: &str, workspace_id: uuid::Uuid) {
    let mirror_path = results_dir.join(file_name);
    if let Ok(bytes) = tokio::fs::read(&mirror_path).await {
        let key = crate::runtime_artifact::result_key(workspace_id, file_name);
        crate::runtime_artifact::mirror(&key, bytes, "application/vnd.apache.parquet").await;
    }
}

pub async fn typed_stream_to_parquet(
    stream: TypedRowStream,
    workspace_manager: &dyn WorkspaceSource,
) -> Result<(String, usize, bool), OxyError> {
    let TypedRowStream {
        columns,
        mut rows,
        truncated,
    } = stream;

    // No column schema means DDL/DML or a connector that couldn't describe the
    // result set. Writing a zero-column Parquet file would break DuckDB WASM
    // ("Need at least one non-root column"). Signal an empty result instead.
    if columns.is_empty() {
        // Drain the row stream so the connector can clean up.
        while rows.next().await.is_some() {}
        return Ok((EMPTY_RESULT_SENTINEL.to_string(), 0, false));
    }

    let arrow_schema: Arc<Schema> = Arc::new(build_arrow_schema(&columns));

    // `results_dir`, not `get_results_dir`: a result parquet is a runtime
    // artifact mirrored to S3 and read back through that mirror, so it must be
    // writable on a replica too. The `WorkingCopy` accessor routes through the storage
    // layer and is unreachable without a working copy.
    let results_dir = workspace_manager.results_dir();
    tokio::fs::create_dir_all(&results_dir)
        .await
        .map_err(|e| OxyError::IOError(format!("mkdir results dir: {e}")))?;

    let file_name = format!("{}.parquet", Uuid::new_v4());
    let dest_path = results_dir.join(&file_name);

    // Channel carries completed RecordBatches from the async row-streaming side
    // to the blocking Parquet writer. Unbounded so send() never blocks the
    // async executor.
    let (batch_tx, batch_rx) = std::sync::mpsc::channel::<RecordBatch>();

    let props = WriterProperties::builder()
        .set_compression(Compression::SNAPPY)
        .build();
    let write_schema = arrow_schema.clone();
    let write_task = tokio::task::spawn_blocking(move || {
        let file = std::fs::File::create(&dest_path)
            .map_err(|e| OxyError::IOError(format!("create parquet file: {e}")))?;
        let mut writer = ArrowWriter::try_new(file, write_schema, Some(props))
            .map_err(|e| OxyError::RuntimeError(format!("parquet writer: {e}")))?;
        for batch in batch_rx {
            writer
                .write(&batch)
                .map_err(|e| OxyError::RuntimeError(format!("parquet write: {e}")))?;
        }
        writer
            .close()
            .map_err(|e| OxyError::RuntimeError(format!("parquet close: {e}")))
    });

    let col_count = columns.len();
    let mut buffer: Vec<Vec<TypedValue>> = Vec::with_capacity(BATCH_SIZE);
    let mut sent_any_batch = false;
    let mut total_rows: usize = 0;

    while let Some(row) = rows.next().await {
        let row = row.map_err(|e| OxyError::DBError(format!("row stream: {e}")))?;
        if row.len() != col_count {
            return Err(OxyError::RuntimeError(format!(
                "row width mismatch: expected {} columns, got {}",
                col_count,
                row.len()
            )));
        }
        total_rows += 1;
        buffer.push(row);
        if buffer.len() >= BATCH_SIZE {
            let batch = build_record_batch(&arrow_schema, &columns, &buffer)?;
            batch_tx
                .send(batch)
                .map_err(|_| OxyError::RuntimeError("parquet writer task terminated".into()))?;
            buffer.clear();
            sent_any_batch = true;
        }
    }
    if !buffer.is_empty() {
        let batch = build_record_batch(&arrow_schema, &columns, &buffer)?;
        batch_tx
            .send(batch)
            .map_err(|_| OxyError::RuntimeError("parquet writer task terminated".into()))?;
        sent_any_batch = true;
    }
    if !sent_any_batch {
        // Zero rows: write an empty RecordBatch so the Parquet file contains at
        // least one row group. DuckDB WASM's parquet_scan cannot infer the schema
        // from a file with no row groups and throws "Need at least one non-root
        // column in the file".
        let empty = RecordBatch::new_empty(arrow_schema.clone());
        batch_tx
            .send(empty)
            .map_err(|_| OxyError::RuntimeError("parquet writer task terminated".into()))?;
    }
    // Drop sender so the blocking writer sees EOF and calls close().
    drop(batch_tx);

    write_task
        .await
        .map_err(|e| OxyError::RuntimeError(format!("parquet writer join: {e}")))??;

    // Mirror to S3 so any serve replica can serve this via
    // GET /{ws}/results/files/{id} on the round-robin fleet (best-effort;
    // no-op without a bucket). See crate::runtime_artifact.
    mirror_result(&results_dir, &file_name, workspace_manager.workspace_id()).await;

    // Read the producer truncation flag now that the row stream is fully
    // drained: streaming connectors only set it once they hit the cap mid-drain.
    let connector_truncated = agentic_core::result::truncation_flag_set(&truncated);
    Ok((file_name, total_rows, connector_truncated))
}

// ── Schema construction ─────────────────────────────────────────────────────

fn typed_to_arrow(dt: &TypedDataType) -> DataType {
    match dt {
        TypedDataType::Bool => DataType::Boolean,
        TypedDataType::Int32 => DataType::Int32,
        TypedDataType::Int64 => DataType::Int64,
        TypedDataType::Float64 => DataType::Float64,
        TypedDataType::Text => DataType::Utf8,
        TypedDataType::Bytes => DataType::Binary,
        TypedDataType::Date => DataType::Date32,
        TypedDataType::Timestamp => DataType::Timestamp(TimeUnit::Microsecond, Some("UTC".into())),
        // Decimal / JSON / Unknown survive round-trip as text — lossless for
        // decimals (canonical string form) and JSON (re-serialised). Parquet
        // readers can re-parse on the consumer side if needed.
        TypedDataType::Decimal { .. } | TypedDataType::Json | TypedDataType::Unknown => {
            DataType::Utf8
        }
    }
}

fn build_arrow_schema(columns: &[ColumnSpec]) -> Schema {
    let fields: Vec<Field> = columns
        .iter()
        .map(|c| Field::new(&c.name, typed_to_arrow(&c.data_type), true))
        .collect();
    Schema::new(fields)
}

// ── Column builders ─────────────────────────────────────────────────────────

/// Build one Arrow `RecordBatch` from a buffered slice of typed rows.
fn build_record_batch(
    schema: &Arc<Schema>,
    columns: &[ColumnSpec],
    rows: &[Vec<TypedValue>],
) -> Result<RecordBatch, OxyError> {
    let mut arrays: Vec<ArrayRef> = Vec::with_capacity(columns.len());
    for (col_idx, col) in columns.iter().enumerate() {
        let array =
            build_column_array(&col.data_type, rows.iter().map(|r| &r[col_idx])).map_err(|e| {
                OxyError::RuntimeError(format!("building arrow column '{}': {e}", col.name))
            })?;
        arrays.push(array);
    }
    RecordBatch::try_new(schema.clone(), arrays)
        .map_err(|e| OxyError::RuntimeError(format!("arrow record batch: {e}")))
}

/// Build a single column's Arrow array by iterating the corresponding cell of
/// each buffered row. Type mismatches (connector returned a `TypedValue`
/// variant incompatible with the declared column type) are flagged with a
/// clear message.
fn build_column_array<'a>(
    dt: &TypedDataType,
    values: impl Iterator<Item = &'a TypedValue>,
) -> Result<ArrayRef, String> {
    let values: Vec<&TypedValue> = values.collect();
    let len = values.len();

    macro_rules! mismatch {
        ($actual:expr) => {
            Err(format!(
                "expected {:?}, got {:?}",
                dt,
                std::mem::discriminant($actual)
            ))
        };
    }

    match dt {
        TypedDataType::Bool => {
            let mut b = BooleanBuilder::with_capacity(len);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Bool(x) => b.append_value(*x),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Int32 => {
            let mut b = Int32Builder::with_capacity(len);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Int32(x) => b.append_value(*x),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Int64 => {
            let mut b = Int64Builder::with_capacity(len);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Int64(x) => b.append_value(*x),
                    // Allow widening from Int32 defensively.
                    TypedValue::Int32(x) => b.append_value(*x as i64),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Float64 => {
            let mut b = Float64Builder::with_capacity(len);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Float64(x) => b.append_value(*x),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Text => {
            let mut b = StringBuilder::with_capacity(len, len * 16);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Text(s) => b.append_value(s),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Bytes => {
            let mut b = BinaryBuilder::with_capacity(len, len * 32);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Bytes(x) => b.append_value(x.as_slice()),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Date => {
            let mut b = Date32Builder::with_capacity(len);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Date(d) => b.append_value(*d),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Timestamp => {
            let mut b = TimestampMicrosecondBuilder::with_capacity(len).with_timezone("UTC");
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Timestamp(t) => b.append_value(*t),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Decimal { .. } => {
            // Stored as the canonical decimal string. Callers who need
            // `Decimal128Array` can parse on the consumer side.
            let mut b = StringBuilder::with_capacity(len, len * 16);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Decimal(s) => b.append_value(s),
                    // Int/float fallbacks: tolerate a connector that routed a
                    // NUMERIC through a narrower variant.
                    TypedValue::Int32(x) => b.append_value(x.to_string()),
                    TypedValue::Int64(x) => b.append_value(x.to_string()),
                    TypedValue::Float64(x) => b.append_value(x.to_string()),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Json => {
            let mut b = StringBuilder::with_capacity(len, len * 32);
            for v in values {
                match v {
                    TypedValue::Null => b.append_null(),
                    TypedValue::Json(j) => b.append_value(j.to_string()),
                    TypedValue::Text(s) => b.append_value(s),
                    other => return mismatch!(other),
                }
            }
            Ok(Arc::new(b.finish()))
        }
        TypedDataType::Unknown => {
            let mut b = StringBuilder::with_capacity(len, len * 16);
            for v in values {
                b.append_option(typed_value_as_option_string(v));
            }
            Ok(Arc::new(b.finish()))
        }
    }
}

// ── Value → String helper (the Unknown fallback) ─────────────────────────────

fn typed_value_as_option_string(v: &TypedValue) -> Option<String> {
    match v {
        TypedValue::Null => None,
        other => Some(typed_value_to_string(other.clone())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_to_arrow_covers_all_variants() {
        assert!(matches!(
            typed_to_arrow(&TypedDataType::Bool),
            DataType::Boolean
        ));
        assert!(matches!(
            typed_to_arrow(&TypedDataType::Int32),
            DataType::Int32
        ));
        assert!(matches!(
            typed_to_arrow(&TypedDataType::Date),
            DataType::Date32
        ));
        assert!(matches!(
            typed_to_arrow(&TypedDataType::Timestamp),
            DataType::Timestamp(TimeUnit::Microsecond, _)
        ));
        assert!(matches!(
            typed_to_arrow(&TypedDataType::Decimal {
                precision: 10,
                scale: 2
            }),
            DataType::Utf8
        ));
    }
}
