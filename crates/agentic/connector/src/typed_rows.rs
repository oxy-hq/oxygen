//! A [`TypedRowStream`] collected into JSON rows: the `Vec<Vec<String>>`
//! shape of `SemanticQueryResponse::Json`, and the `{column: value}` objects a
//! custom app's `/query` and `/semantic-query` return. Down from the
//! workspace runtime's `typed_stream` (domain S3-7, CA-b), whose Parquet sink
//! stays there; both custom-app surfaces and the runtime name it here.

use agentic_core::result::{TypedRowStream, TypedValue};
use futures::StreamExt;
use oxy_shared::errors::OxyError;

/// Collect a [`TypedRowStream`] into the `Vec<Vec<String>>` shape used by
/// `SemanticQueryResponse::Json`. The first row is the header (column names);
/// subsequent rows are cell strings.
pub async fn typed_stream_to_json_array(
    stream: TypedRowStream,
) -> Result<Vec<Vec<String>>, OxyError> {
    let TypedRowStream {
        columns, mut rows, ..
    } = stream;
    let header: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let mut out: Vec<Vec<String>> = vec![header];

    while let Some(row) = rows.next().await {
        let row = row.map_err(|e| OxyError::DBError(format!("row stream: {e}")))?;
        out.push(row.into_iter().map(typed_value_to_string).collect());
    }
    Ok(out)
}

/// Collect a [`TypedRowStream`] into `Vec<JsonValue>` where each row is a
/// `{column_name: value}` object with values preserved as native JSON types
/// (numbers stay numbers, bools stay bools, NULL → JSON null). This is the
/// shape custom-app producers return — charting libraries inside bundles
/// expect numeric axes, so we don't stringify everything the way the legacy
/// `Vec<Vec<String>>` shape does.
///
/// Returns `(rows, connector_truncated)`. `connector_truncated` is `true` when
/// the connector stopped early at its [`ResultCap`](crate::ResultCap)
/// backstop — the external `/query` + `/semantic-query` proxies must OR this
/// into their own length check (`len() == MAX_ROWS` for `/query`, which wraps
/// at the cap; `len() > MAX_ROWS` for `/semantic-query`, which wraps at
/// `MAX_ROWS + 1`), or a wide-row byte-truncation that stopped below
/// `MAX_ROWS` reads as a complete result.

pub async fn typed_stream_to_json_objects(
    stream: TypedRowStream,
) -> Result<(Vec<serde_json::Value>, bool), OxyError> {
    let TypedRowStream {
        columns,
        mut rows,
        truncated,
    } = stream;
    let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
    let mut out: Vec<serde_json::Value> = Vec::new();

    while let Some(row) = rows.next().await {
        let row = row.map_err(|e| OxyError::DBError(format!("row stream: {e}")))?;
        let mut obj = serde_json::Map::with_capacity(names.len());
        for (i, cell) in row.into_iter().enumerate() {
            let name = names.get(i).cloned().unwrap_or_else(|| format!("col_{i}"));
            obj.insert(name, typed_value_to_json(cell));
        }
        out.push(serde_json::Value::Object(obj));
    }
    // Read the producer truncation flag now that the stream is drained, and
    // return it alongside the rows: the custom-app `/query` + `/semantic-query`
    // proxies infer truncation from the row count, which misses a wide-row
    // byte-truncation that stopped *below* MAX_ROWS. Callers OR this in.
    let connector_truncated = agentic_core::result::truncation_flag_set(&truncated);
    Ok((out, connector_truncated))
}

/// Sibling of [`typed_value_to_string`] that preserves native JSON types.
/// Decimals, dates, timestamps, and JSON blobs round-trip as strings (or
/// nested JSON values for the JSON case) so consumers can re-parse without
/// guessing the original cell type from a flat string.
fn typed_value_to_json(v: TypedValue) -> serde_json::Value {
    use serde_json::Value;
    match v {
        TypedValue::Null => Value::Null,
        TypedValue::Bool(b) => Value::Bool(b),
        TypedValue::Int32(n) => Value::from(n),
        TypedValue::Int64(n) => Value::from(n),
        TypedValue::Float64(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        TypedValue::Text(s) => Value::String(s),
        TypedValue::Bytes(b) => Value::String(format!("<{} bytes>", b.len())),
        TypedValue::Date(d) => Value::String(format_date(d)),
        TypedValue::Timestamp(t) => Value::String(format_timestamp_micros(t)),
        TypedValue::Decimal(s) => Value::String(s),
        TypedValue::Json(j) => j,
    }
}

/// Render a single [`TypedValue`] as the display string used by the JSON
/// response shape. NULL becomes the empty string so the existing JSON contract
/// (`Vec<Vec<String>>`) is preserved.
pub fn typed_value_to_string(v: TypedValue) -> String {
    match v {
        TypedValue::Null => String::new(),
        TypedValue::Bool(b) => b.to_string(),
        TypedValue::Int32(n) => n.to_string(),
        TypedValue::Int64(n) => n.to_string(),
        TypedValue::Float64(f) => f.to_string(),
        TypedValue::Text(s) => s,
        TypedValue::Bytes(b) => format!("<{} bytes>", b.len()),
        // Arrow `Date32`: days since 1970-01-01.
        TypedValue::Date(d) => format_date(d),
        // Arrow `Timestamp(Microsecond, UTC)`: micros since epoch.
        TypedValue::Timestamp(t) => format_timestamp_micros(t),
        TypedValue::Decimal(s) => s,
        TypedValue::Json(j) => j.to_string(),
    }
}

fn format_date(days_since_epoch: i32) -> String {
    // Reuse the same algorithm used by the Airhouse parser to avoid a chrono
    // dep in this module. Keeping this in-file rather than shared since the
    // two copies will likely diverge as we add more backend-specific
    // formatting over time.
    let z = days_since_epoch as i64 + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe as i64 + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn format_timestamp_micros(micros: i64) -> String {
    let secs = micros.div_euclid(1_000_000);
    let us = micros.rem_euclid(1_000_000);
    let days = secs.div_euclid(86_400) as i32;
    let sod = secs.rem_euclid(86_400);
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    let date = format_date(days);
    if us == 0 {
        format!("{date} {h:02}:{m:02}:{s:02}")
    } else {
        format!("{date} {h:02}:{m:02}:{s:02}.{us:06}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::result::{ColumnSpec, TypedDataType};

    #[test]
    fn format_date_round_trips_epoch() {
        assert_eq!(format_date(0), "1970-01-01");
        assert_eq!(format_date(20_565), "2026-04-22");
    }

    #[test]
    fn format_timestamp_renders_date_only_when_time_is_zero() {
        assert_eq!(format_timestamp_micros(0), "1970-01-01 00:00:00");
        assert_eq!(
            format_timestamp_micros(1_500_000),
            "1970-01-01 00:00:01.500000"
        );
    }

    #[test]
    fn typed_value_to_string_handles_nulls_and_scalars() {
        assert_eq!(typed_value_to_string(TypedValue::Null), "");
        assert_eq!(typed_value_to_string(TypedValue::Int64(-7)), "-7");
        assert_eq!(typed_value_to_string(TypedValue::Text("hi".into())), "hi");
    }

    #[tokio::test]
    async fn json_objects_surfaces_connector_truncation_flag() {
        use agentic_core::result::{TypedRowError, TypedRowStream};
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;

        let columns = vec![ColumnSpec {
            name: "n".into(),
            data_type: TypedDataType::Int64,
        }];
        let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> =
            vec![Ok(vec![TypedValue::Int64(1)])];
        // Producer flagged the result partial *below* the row cap — the wide-row
        // byte-truncation case the proxies' `len() == MAX_ROWS` check misses.
        let flag = Arc::new(AtomicBool::new(true));
        let stream = TypedRowStream::from_rows(columns, rows).with_truncation(flag);

        let (objects, truncated) = typed_stream_to_json_objects(stream).await.unwrap();
        assert_eq!(objects.len(), 1);
        assert!(truncated, "must surface the connector truncation flag");
    }

    #[tokio::test]
    async fn json_objects_not_truncated_without_flag() {
        use agentic_core::result::{TypedRowError, TypedRowStream};

        let columns = vec![ColumnSpec {
            name: "n".into(),
            data_type: TypedDataType::Int64,
        }];
        let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> =
            vec![Ok(vec![TypedValue::Int64(1)])];
        let stream = TypedRowStream::from_rows(columns, rows); // truncated: None

        let (_objects, truncated) = typed_stream_to_json_objects(stream).await.unwrap();
        assert!(!truncated, "no flag → not truncated");
    }
}
