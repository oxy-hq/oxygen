//! What the schema loader refuses before it connects, and how it reads the
//! rows a connector returns. No statement here reaches an engine.

use std::future::Future;
use std::sync::Arc;

use std::sync::atomic::{AtomicUsize, Ordering};

use agentic_core::connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use agentic_core::result::{ColumnSpec, TypedDataType, TypedRowStream, TypedValue};
use oxy_config::model::{Database, DatabaseType};
use oxy_platform::secrets::store::SecretsManager;
use oxy_shared::errors::OxyError;

use super::rows::{DDLRecord, SchemaRecord, ddl_records, partition_flag, schema_records};
use super::{GetSchemaQuery, SchemaLoader};
use crate::inspector::Rows;

fn database(yaml: &str) -> Database {
    Database {
        name: "w".to_string(),
        database_type: serde_yaml::from_str::<DatabaseType>(yaml).expect("a database type"),
    }
}

type Connecting =
    std::pin::Pin<Box<dyn Future<Output = Result<Arc<dyn DatabaseConnector>, OxyError>> + Send>>;

/// A `connect` the loader must not reach: the test fails if it does.
fn never_connect() -> impl FnOnce() -> Connecting {
    || -> Connecting { panic!("the schema loader connected before refusing the database") }
}

async fn refusal(db: &Database) -> String {
    let secrets = SecretsManager::from_environment().expect("secrets");
    match SchemaLoader::from_database(db, never_connect(), &secrets).await {
        Err(OxyError::ConfigurationError(message)) => message,
        Err(other) => panic!("expected a ConfigurationError, got {other:?}"),
        Ok(_) => panic!("expected a refusal"),
    }
}

#[tokio::test]
async fn an_airhouse_managed_database_is_refused_before_any_connect() {
    let message = refusal(&database("type: airhouse_managed")).await;
    assert!(
        message.contains("Schema loading of airhouse_managed databases is not supported here"),
        "{message}"
    );
}

#[tokio::test]
async fn a_snowflake_key_file_is_refused_before_any_connect_and_names_the_secret_form() {
    let message = refusal(&database(
        "type: snowflake\naccount: a\nusername: u\nwarehouse: w\ndatabase: d\nprivate_key_path: key.p8",
    ))
    .await;
    assert!(message.contains("private_key_path"), "{message}");
    assert!(message.contains("private_key_var"), "{message}");
}

fn t(s: &str) -> TypedValue {
    TypedValue::Text(s.to_string())
}

fn result(columns: &[&str], rows: Vec<Vec<TypedValue>>) -> Rows {
    Rows {
        columns: columns.iter().map(|c| c.to_string()).collect(),
        rows,
    }
}

/// A connector that answers every statement with one fixed catalog result
/// and counts the statements. `execute_query` (sample + count + stats)
/// panics. Mirrors the inspector's fake.
struct OneStatement {
    statements: AtomicUsize,
    columns: Vec<&'static str>,
    rows: Vec<Vec<TypedValue>>,
}

#[async_trait::async_trait]
impl DatabaseConnector for OneStatement {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    async fn execute_query(
        &self,
        _sql: &str,
        _sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        panic!("the loader ran execute_query, which adds a count and stats statements")
    }

    async fn execute_query_full(&self, _sql: &str) -> Result<TypedRowStream, ConnectorError> {
        self.statements.fetch_add(1, Ordering::SeqCst);
        Ok(TypedRowStream::from_rows(
            self.columns
                .iter()
                .map(|c| ColumnSpec {
                    name: c.to_string(),
                    data_type: TypedDataType::Text,
                })
                .collect(),
            self.rows.clone().into_iter().map(Ok).collect(),
        ))
    }
}

#[tokio::test]
async fn each_load_runs_exactly_one_statement_per_query() {
    let db = database("type: duckdb\ndataset: data");
    // One result both readers can parse: the schema columns and the DDL ones.
    let c = Arc::new(OneStatement {
        statements: AtomicUsize::new(0),
        columns: vec![
            "table_schema",
            "database_name",
            "table_name",
            "column_name",
            "data_type",
            "is_partitioning_column",
            "comment",
            "ddl",
        ],
        rows: vec![vec![
            t("main"),
            t("db"),
            t("orders"),
            t("id"),
            t("INTEGER"),
            TypedValue::Bool(false),
            TypedValue::Null,
            t("CREATE TABLE orders (id INTEGER);"),
        ]],
    });
    let secrets = SecretsManager::from_environment().expect("secrets");
    let connector = c.clone();
    let connect = move || -> Connecting {
        Box::pin(async move { Ok(connector as Arc<dyn DatabaseConnector>) })
    };
    let loader = SchemaLoader::from_database(&db, connect, &secrets)
        .await
        .expect("a loader");

    let models = loader.load_schema().await.expect("models");
    let schema_queries = db.get_schemas_queries().unwrap().len();
    assert_eq!(c.statements.load(Ordering::SeqCst), schema_queries);
    assert_eq!(models["main"]["orders"].dimensions[0].name, "id");

    let ddls = loader.load_ddl().await.expect("ddls");
    let ddl_queries = db.get_ddl_queries().unwrap().len();
    assert_eq!(
        c.statements.load(Ordering::SeqCst),
        schema_queries + ddl_queries
    );
    assert_eq!(ddls["main"], "CREATE TABLE orders (id INTEGER);\n");
}

#[test]
fn the_partition_flag_reads_every_way_an_engine_returns_a_boolean() {
    for (cell, want) in [
        (TypedValue::Bool(true), true),
        (TypedValue::Bool(false), false),
        (TypedValue::Int32(1), true),
        (TypedValue::Int64(0), false),
        (TypedValue::Float64(1.0), true),
        (t("true"), true),
        (t("false"), false),
        (t("YES"), true),
        (t("NO"), false),
        (t("yes"), true),
    ] {
        assert_eq!(partition_flag(&cell).unwrap(), want, "{cell:?}");
    }
    for cell in [TypedValue::Null, t("maybe")] {
        assert!(partition_flag(&cell).is_err(), "{cell:?}");
    }
}

#[test]
fn schema_rows_are_read_by_name_with_each_dialects_aliases_and_any_case() {
    // Snowflake / BigQuery / Postgres shape (upper-cased, as Snowflake answers).
    let information_schema = result(
        &[
            "TABLE_SCHEMA",
            "TABLE_NAME",
            "COLUMN_NAME",
            "DATA_TYPE",
            "IS_PARTITIONING_COLUMN",
            "DESCRIPTION",
        ],
        vec![vec![t("s"), t("t"), t("c"), t("INT"), t("NO"), t("the id")]],
    );
    // ClickHouse's `system.columns`.
    let clickhouse = result(
        &[
            "database",
            "table",
            "name",
            "type",
            "is_in_partition_key",
            "comment",
        ],
        vec![vec![
            t("s"),
            t("t"),
            t("c"),
            t("UInt8"),
            TypedValue::Int64(1),
            TypedValue::Null,
        ]],
    );
    // DuckDB: a `database_name`, and `column_comment`.
    let duckdb = result(
        &[
            "table_schema",
            "database_name",
            "table_name",
            "column_name",
            "data_type",
            "is_partitioning_column",
            "column_comment",
        ],
        vec![vec![
            t("s"),
            t("db"),
            t("t"),
            t("c"),
            t("INTEGER"),
            t("false"),
            TypedValue::Null,
        ]],
    );
    let record = |database_name: Option<&str>, data_type: &str, part: bool, desc: Option<&str>| {
        SchemaRecord {
            database_name: database_name.map(str::to_string),
            dataset: "s".into(),
            table_name: "t".into(),
            column_name: "c".into(),
            data_type: data_type.into(),
            is_partitioning_column: part,
            description: desc.map(str::to_string),
        }
    };
    assert_eq!(
        schema_records(&information_schema).unwrap(),
        vec![record(None, "INT", false, Some("the id"))]
    );
    assert_eq!(
        schema_records(&clickhouse).unwrap(),
        vec![record(None, "UInt8", true, None)]
    );
    assert_eq!(
        schema_records(&duckdb).unwrap(),
        vec![record(Some("db"), "INTEGER", false, None)]
    );
}

#[test]
fn a_query_missing_a_required_column_is_an_error() {
    let r = result(&["table_schema", "table_name"], vec![vec![t("s"), t("t")]]);
    assert!(matches!(schema_records(&r), Err(OxyError::RuntimeError(_))));
}

#[test]
fn ddl_rows_are_read_by_name_including_clickhouses() {
    let duckdb = result(
        &["table_schema", "ddl"],
        vec![vec![t("s"), t("CREATE TABLE a")]],
    );
    let clickhouse = result(
        &["database", "create_table_query"],
        vec![vec![t("s"), t("CREATE TABLE b")]],
    );
    assert_eq!(
        ddl_records(&duckdb).unwrap(),
        vec![DDLRecord {
            dataset: "s".into(),
            ddl: "CREATE TABLE a".into()
        }]
    );
    assert_eq!(
        ddl_records(&clickhouse).unwrap(),
        vec![DDLRecord {
            dataset: "s".into(),
            ddl: "CREATE TABLE b".into()
        }]
    );
}
