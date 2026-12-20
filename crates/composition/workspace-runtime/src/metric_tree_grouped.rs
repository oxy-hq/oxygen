//! [`MetricTreeRunner::run_query_grouped_checked`] for
//! [`OxyMetricTreeRunner`](crate::metric_tree_runner::OxyMetricTreeRunner): a
//! grouped read that keeps what [`MetricTreeRunner::run_query_grouped`] loses.
//!
//! - **Truncation.** The shared executor reads rows through a path that drops
//!   the connector's `truncated` flag, so a read cut at the connector's result
//!   cap looks complete. This one reads the stream itself and returns the flag.
//! - **Nulls.** A NULL key or measure is `None`, never `"null"` or `0.0`.
//! - **Types.** Cells keep their native type: an integer key reads `"123"`, not
//!   the `"123.0"` the string round trip makes of it; a decimal measure, which
//!   the connector hands over as text, is parsed, and refused when it is not a
//!   number.
//! - **Timezones.** A non-UTC request is padded and trimmed back, as
//!   `run_time_series` is ([`pad_grouped_request`]).
//!
//! It reads the warehouse, never a rollup: a rollup can be stale during its
//! rebuild, and a caller of the checked read wants the complete answer or a
//! refusal (a monitor scan declines one for the same reason).
//!
//! [`MetricTreeRunner::run_query_grouped_checked`]: oxy_airlayer_compat::MetricTreeRunner::run_query_grouped_checked
//! [`MetricTreeRunner::run_query_grouped`]: oxy_airlayer_compat::MetricTreeRunner::run_query_grouped

use agentic_connector::write_hold::hold_if;
use agentic_core::result::TypedRowStream;
use chrono::NaiveDate;
use oxy_airlayer_compat::engine::query::QueryRequest;
use oxy_airlayer_compat::metric_tree_series::{label_in_window, pad_grouped_request};
use oxy_airlayer_compat::{GroupedRows, MetricTreeRunnerError};
use serde_json::{Map, Value};

use crate::metric_tree_runner::{RunInputs, resolve_database};

fn op(e: impl std::fmt::Display) -> MetricTreeRunnerError {
    MetricTreeRunnerError::Op(e.to_string())
}

/// Run `request` grouped by `keys` in `timezone`, as the trait method promises.
pub(crate) async fn run_checked(
    inputs: RunInputs,
    request: QueryRequest,
    keys: Vec<String>,
    timezone: Option<String>,
) -> Result<GroupedRows, MetricTreeRunnerError> {
    let (request, shape) = prepare(request, &keys, timezone)?;
    let stream = execute(&inputs, &request).await?;
    shape.read(stream).await
}

async fn execute(
    inputs: &RunInputs,
    request: &QueryRequest,
) -> Result<TypedRowStream, MetricTreeRunnerError> {
    let engine = &inputs.engine;
    let compiled = engine.compile_query(request).map_err(op)?;
    let sql = oxy_airlayer_compat::substitute_params(
        &oxy_airlayer_compat::request_dialect(engine, request),
        &compiled.sql,
        &compiled.params,
    );
    let database = resolve_database(engine, request, &inputs.databases).map_err(op)?;
    let wm = &*inputs.workspace_manager;
    let conn = (inputs.connect)
        .build_connector_for_db(
            wm,
            &database,
            Some(inputs.user_id),
            Some(inputs.role.clone()),
        )
        .await
        .map_err(op)?;
    let session = crate::hold_session::session_of(wm, &database);
    let conn = hold_if(inputs.connect.holds_writes, conn, &database, session);
    conn.execute_query_full(&sql).await.map_err(op)
}

/// How to read one response: the measure's column, the keys' columns, and the
/// bucket column with the window to trim it to.
#[derive(Debug, PartialEq)]
struct Shape {
    measure: String,
    keys: Vec<String>,
    trim: Option<(usize, (NaiveDate, NaiveDate))>,
}

/// The request as sent (timezone set, range padded) and how to read its rows.
fn prepare(
    mut request: QueryRequest,
    keys: &[String],
    timezone: Option<String>,
) -> Result<(QueryRequest, Shape), MetricTreeRunnerError> {
    let measure = (request.measures.first().cloned())
        .ok_or_else(|| op("run_query_grouped_checked: request has no measure"))?;
    let window = pad_grouped_request(&mut request, timezone);
    // The bucket's key, as `run_query_grouped` names it: `view.dim.granularity`.
    let bucket = (request.time_dimensions.first()).and_then(|td| {
        let name = format!("{}.{}", td.dimension, td.granularity.as_deref()?);
        keys.iter().position(|k| *k == name)
    });
    let shape = Shape {
        // The same aliasing as the other grouped reads: `view.member` comes back
        // keyed `view__member`, a bucketed time dimension `view__member__day`.
        measure: measure.replace('.', "__"),
        keys: keys.iter().map(|k| k.replace('.', "__")).collect(),
        trim: bucket.zip(window),
    };
    Ok((request, shape))
}

impl Shape {
    async fn read(&self, stream: TypedRowStream) -> Result<GroupedRows, MetricTreeRunnerError> {
        let (objects, truncated) =
            (agentic_connector::typed_rows::typed_stream_to_json_objects(stream).await)
                .map_err(op)?;
        let mut rows = Vec::with_capacity(objects.len());
        for object in objects {
            let Value::Object(row) = object else {
                return Err(op("a grouped row is not an object"));
            };
            let key = (self.keys.iter())
                .map(|k| cell(&row, k).map(text))
                .collect::<Result<Vec<_>, _>>()?;
            if !self.keeps(&key) {
                continue;
            }
            rows.push((key, number(cell(&row, &self.measure)?)?));
        }
        Ok(GroupedRows { rows, truncated })
    }

    /// Outside the caller's window: padding, trimmed back off.
    fn keeps(&self, key: &[Option<String>]) -> bool {
        match self.trim {
            Some((i, window)) => (key[i].as_deref()).is_none_or(|l| label_in_window(l, window)),
            None => true,
        }
    }
}

/// A column every row carries (the connector writes NULLs too): a missing one
/// is a mismatched alias, refused rather than read as NULL.
fn cell<'a>(row: &'a Map<String, Value>, column: &str) -> Result<&'a Value, MetricTreeRunnerError> {
    row.get(column)
        .ok_or_else(|| op(format!("the result has no column `{column}`")))
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        v => Some(v.to_string()),
    }
}

fn number(v: &Value) -> Result<Option<f64>, MetricTreeRunnerError> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => Ok(n.as_f64()),
        // Decimals arrive as text.
        Value::String(s) => (s.trim().parse::<f64>().map(Some))
            .map_err(|_| op(format!("measure value `{s}` is not a number"))),
        v => Err(op(format!("measure value `{v}` is not a number"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentic_core::result::{ColumnSpec, TypedDataType, TypedRowError, TypedValue};
    use oxy_airlayer_compat::engine::query::TimeDimensionQuery;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    const KEYS: [&str; 2] = ["stores.id", "sales.date.day"];

    fn keys() -> Vec<String> {
        KEYS.iter().map(|k| k.to_string()).collect()
    }

    fn request(range: [&str; 2]) -> QueryRequest {
        QueryRequest {
            measures: vec!["sales.units".into()],
            dimensions: vec!["stores.id".into()],
            time_dimensions: vec![TimeDimensionQuery {
                dimension: "sales.date".into(),
                granularity: Some("day".into()),
                date_range: Some(range.iter().map(|s| s.to_string()).collect()),
            }],
            ..QueryRequest::new()
        }
    }

    fn stream(rows: Vec<[TypedValue; 3]>) -> TypedRowStream {
        let col = |name: &str| ColumnSpec {
            name: name.into(),
            data_type: TypedDataType::Text,
        };
        let columns = vec![
            col("stores__id"),
            col("sales__date__day"),
            col("sales__units"),
        ];
        let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> =
            rows.into_iter().map(|r| Ok(r.to_vec())).collect();
        TypedRowStream::from_rows(columns, rows)
    }

    fn t(s: &str) -> TypedValue {
        TypedValue::Text(s.into())
    }

    async fn read(range: [&str; 2], tz: Option<&str>, s: TypedRowStream) -> GroupedRows {
        let (_, shape) = prepare(request(range), &keys(), tz.map(String::from)).unwrap();
        shape.read(s).await.unwrap()
    }

    #[tokio::test]
    async fn a_capped_stream_reads_as_truncated() {
        let rows = vec![[t("A"), t("2026-01-10"), TypedValue::Float64(1.0)]];
        let flag = Arc::new(AtomicBool::new(true));
        let got = read(
            ["2026-01-10", "2026-01-10"],
            None,
            stream(rows).with_truncation(flag),
        )
        .await;
        assert!(got.truncated, "the connector's cap must surface");
        assert_eq!(got.rows.len(), 1);
        let rows = vec![[t("A"), t("2026-01-10"), TypedValue::Float64(1.0)]];
        let got = read(["2026-01-10", "2026-01-10"], None, stream(rows)).await;
        assert!(!got.truncated, "no flag is not truncated");
    }

    #[tokio::test]
    async fn null_cells_are_none_not_zero_or_text() {
        let rows = vec![
            [t("A"), t("2026-01-10"), TypedValue::Null],
            [TypedValue::Null, t("2026-01-10"), TypedValue::Float64(2.0)],
            [TypedValue::Int64(123), t("2026-01-10"), t("4.50")],
        ];
        let got = read(["2026-01-10", "2026-01-10"], None, stream(rows)).await;
        let day = Some("2026-01-10".to_string());
        assert_eq!(
            got.rows,
            vec![
                (vec![Some("A".into()), day.clone()], None),
                (vec![None, day.clone()], Some(2.0)),
                (vec![Some("123".into()), day], Some(4.5)),
            ]
        );
    }

    #[tokio::test]
    async fn a_non_numeric_measure_refuses() {
        let rows = vec![[t("A"), t("2026-01-10"), t("lots")]];
        let (_, shape) = prepare(request(["2026-01-10", "2026-01-10"]), &keys(), None).unwrap();
        assert!(shape.read(stream(rows)).await.is_err());
    }

    #[tokio::test]
    async fn a_non_utc_request_is_padded_and_trimmed_back() {
        let tz = Some("America/Los_Angeles".to_string());
        let (sent, shape) = prepare(request(["2026-01-10", "2026-01-12"]), &keys(), tz).unwrap();
        assert_eq!(sent.timezone.as_deref(), Some("America/Los_Angeles"));
        let range = sent.time_dimensions[0].date_range.clone().unwrap();
        assert_eq!(range, vec!["2026-01-09", "2026-01-14"], "padded both sides");
        let rows = [
            "2026-01-09",
            "2026-01-10",
            "2026-01-12 00:00:00",
            "2026-01-13",
        ]
        .map(|d| [t("A"), t(d), TypedValue::Float64(1.0)])
        .to_vec();
        let got = shape.read(stream(rows)).await.unwrap();
        let kept: Vec<_> = got
            .rows
            .iter()
            .map(|(k, _)| k[1].clone().unwrap())
            .collect();
        assert_eq!(kept, vec!["2026-01-10", "2026-01-12 00:00:00"]);
    }

    #[test]
    fn a_utc_request_is_sent_as_given() {
        let utc = |tz: Option<&str>| {
            let (sent, shape) = prepare(
                request(["2026-01-10", "2026-01-12"]),
                &keys(),
                tz.map(String::from),
            )
            .unwrap();
            let mut want = request(["2026-01-10", "2026-01-12"]);
            want.timezone = tz.map(String::from);
            let json = |r: &QueryRequest| serde_json::to_value(r).unwrap();
            assert_eq!(json(&sent), json(&want));
            assert_eq!(shape.trim, None);
        };
        utc(None);
        utc(Some("UTC"));
    }
}
