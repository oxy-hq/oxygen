//! What the inspector refuses before it connects, and how it reads the rows
//! a connector returns. No statement here reaches an engine.

use std::future::Future;
use std::sync::Arc;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use agentic_core::connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use agentic_core::result::{ColumnSpec, TypedDataType, TypedRowStream, TypedValue};
use oxy_config::model::{Database, DatabaseType};
use oxy_shared::errors::OxyError;

use super::{
    Rows, collect, count, inspect_database, inspect_rows, inspect_schema_tables, inspect_schemas,
    schema_summary_rows, table_summary_rows,
};

fn database(yaml: &str) -> Database {
    Database {
        name: "w".to_string(),
        database_type: serde_yaml::from_str::<DatabaseType>(yaml).expect("a database type"),
    }
}

type Connecting =
    std::pin::Pin<Box<dyn Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>> + Send>>;

/// A `connect` the inspector must not reach: the test fails if it does.
fn never_connect() -> impl FnOnce() -> Connecting {
    || -> Connecting { panic!("the inspector connected before refusing the database") }
}

fn refused(result: Result<impl std::fmt::Debug, OxyError>) -> String {
    match result {
        Err(OxyError::ConfigurationError(message)) => message,
        other => panic!("expected a ConfigurationError, got {other:?}"),
    }
}

#[tokio::test]
async fn an_airhouse_managed_database_is_refused_before_any_connect() {
    let db = database("type: airhouse_managed");
    for message in [
        refused(inspect_database(&db, never_connect(), None).await),
        refused(inspect_schemas(&db, never_connect()).await),
        refused(inspect_schema_tables(&db, "public", never_connect()).await),
    ] {
        assert!(
            message.contains("airhouse_managed databases is not supported here"),
            "{message}"
        );
    }
}

#[tokio::test]
async fn a_snowflake_key_file_is_refused_before_any_connect_and_names_the_secret_form() {
    let db = database(
        "type: snowflake\naccount: a\nusername: u\nwarehouse: w\ndatabase: d\nprivate_key_path: key.p8",
    );
    for message in [
        refused(inspect_database(&db, never_connect(), None).await),
        refused(inspect_schemas(&db, never_connect()).await),
        refused(inspect_schema_tables(&db, "PUBLIC", never_connect()).await),
    ] {
        assert!(message.contains("private_key_path"), "{message}");
        assert!(message.contains("private_key_var"), "{message}");
    }
}

fn stream(columns: &[&str], rows: Vec<Vec<TypedValue>>) -> TypedRowStream {
    TypedRowStream::from_rows(
        columns
            .iter()
            .map(|c| ColumnSpec {
                name: c.to_string(),
                data_type: TypedDataType::Text,
            })
            .collect(),
        rows.into_iter().map(Ok).collect(),
    )
}

fn rows(columns: &[&str], rows: Vec<Vec<TypedValue>>) -> Rows {
    Rows {
        columns: columns.iter().map(|c| c.to_string()).collect(),
        rows,
    }
}

fn t(s: &str) -> TypedValue {
    TypedValue::Text(s.to_string())
}

/// A connector that answers one fixed catalog result and counts the
/// statements it is sent. `execute_query` (sample + count + stats) panics.
struct OneStatement {
    statements: AtomicUsize,
    columns: Vec<&'static str>,
    rows: Vec<Vec<TypedValue>>,
}

impl OneStatement {
    fn new(columns: &[&'static str], rows: Vec<Vec<TypedValue>>) -> Arc<Self> {
        Arc::new(Self {
            statements: AtomicUsize::new(0),
            columns: columns.to_vec(),
            rows,
        })
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for OneStatement {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::Postgres
    }

    async fn execute_query(
        &self,
        _sql: &str,
        _sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        panic!("the inspector ran execute_query, which adds a count and stats statements")
    }

    async fn execute_query_full(&self, _sql: &str) -> Result<TypedRowStream, ConnectorError> {
        self.statements.fetch_add(1, Ordering::SeqCst);
        Ok(stream(&self.columns, self.rows.clone()))
    }
}

fn connecting(c: Arc<OneStatement>) -> impl FnOnce() -> Connecting {
    move || -> Connecting { Box::pin(async move { Ok(c as Arc<dyn DatabaseConnector>) }) }
}

#[tokio::test]
async fn each_inspect_call_runs_exactly_one_statement() {
    let db = database("type: postgres\nhost: h\nuser: u\ndatabase: d");

    let c = OneStatement::new(
        &["table_schema", "table_name", "column_count"],
        vec![vec![t("public"), t("orders"), TypedValue::Int64(3)]],
    );
    let r = inspect_database(&db, connecting(c.clone()), None)
        .await
        .unwrap();
    assert_eq!(c.statements.load(Ordering::SeqCst), 1);
    assert_eq!(r.table_count, 1);

    let c = OneStatement::new(
        &["table_schema", "table_count"],
        vec![vec![t("public"), TypedValue::Int64(2)]],
    );
    let r = inspect_schemas(&db, connecting(c.clone())).await.unwrap();
    assert_eq!(c.statements.load(Ordering::SeqCst), 1);
    assert_eq!(r.schemas[0].table_count, 2);

    let c = OneStatement::new(
        &["table_name", "column_count"],
        vec![vec![t("orders"), TypedValue::Int32(4)]],
    );
    let r = inspect_schema_tables(&db, "public", connecting(c.clone()))
        .await
        .unwrap();
    assert_eq!(c.statements.load(Ordering::SeqCst), 1);
    assert_eq!(r.tables[0].column_count, 4);
}

#[tokio::test]
async fn a_stream_its_producer_cut_short_is_an_error_not_a_short_list() {
    let mut cut = stream(&["table_name", "column_count"], vec![vec![t("a"), t("1")]]);
    cut.truncated = Some(Arc::new(AtomicBool::new(true)));
    assert!(matches!(collect(cut).await, Err(OxyError::RuntimeError(_))));
    let all = stream(&["table_name", "column_count"], vec![vec![t("a"), t("1")]]);
    assert_eq!(collect(all).await.expect("every row").rows.len(), 1);
}

#[test]
fn columns_are_found_by_name_whatever_their_case_or_alias() {
    // Snowflake upper-cases; the others answer the aliases the queries name.
    let upper = rows(
        &["TABLE_SCHEMA", "TABLE_NAME", "COLUMN_COUNT"],
        vec![vec![t("S"), t("T"), TypedValue::Int64(3)]],
    );
    assert_eq!(
        inspect_rows(&upper).unwrap(),
        vec![("S".into(), "T".into(), 3)]
    );
    let lower = rows(
        &["column_count", "schema", "table"],
        vec![vec![TypedValue::Int64(4), t("s"), t("t")]],
    );
    assert_eq!(
        inspect_rows(&lower).unwrap(),
        vec![("s".into(), "t".into(), 4)]
    );
    let schemas = rows(&["Table_Schema", "Table_Count"], vec![vec![t("s"), t("2")]]);
    assert_eq!(
        schema_summary_rows(&schemas).unwrap(),
        vec![("s".into(), 2)]
    );
    let tables = rows(&["table_name", "column_count"], vec![vec![t("t"), t("5")]]);
    assert_eq!(table_summary_rows(&tables).unwrap(), vec![("t".into(), 5)]);
}

#[test]
fn a_missing_column_is_an_error() {
    let r = rows(&["table_name"], vec![vec![t("t")]]);
    assert!(matches!(
        table_summary_rows(&r),
        Err(OxyError::RuntimeError(_))
    ));
}

#[test]
fn every_count_type_an_engine_returns_reads_as_the_count() {
    // 32- and 64-bit integers, a whole float, a DECIMAL, and text spelling
    // either (an untyped stream answers every column as text).
    for (cell, want) in [
        (TypedValue::Int32(7), 7),
        (TypedValue::Int64(4_294_967_296), 4_294_967_296),
        (TypedValue::Float64(9.0), 9),
        (TypedValue::Decimal("12.000".into()), 12),
        (t("12"), 12),
        (t(" 12 "), 12),
        (t("12.000"), 12),
        (t("0"), 0),
    ] {
        assert_eq!(count(&cell, "n").unwrap(), want, "{cell:?}");
    }
    for cell in [
        TypedValue::Null,
        TypedValue::Bool(true),
        TypedValue::Float64(1.5),
        t("many"),
        t("1.5"),
    ] {
        assert!(count(&cell, "n").is_err(), "{cell:?}");
    }
}
