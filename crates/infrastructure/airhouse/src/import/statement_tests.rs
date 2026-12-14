//! `load_with`'s statements, their order and each refusal path, against the
//! stand-in tenant of the parent module.

use super::*;

/// A sink that keeps every statement the load sends, in order, and can refuse
/// the first statement starting with a given prefix, in front of a real DuckDB.
struct RecordingSink {
    inner: DuckSink,
    executed: Mutex<Vec<String>>,
    counted: Mutex<Vec<String>>,
    refuse_prefix: Option<&'static str>,
    refuse_rollback: bool,
    refuse_count: bool,
}

impl RecordingSink {
    fn new() -> Self {
        Self {
            inner: DuckSink::new(),
            executed: Mutex::new(Vec::new()),
            counted: Mutex::new(Vec::new()),
            refuse_prefix: None,
            refuse_rollback: false,
            refuse_count: false,
        }
    }

    fn refusing(prefix: &'static str) -> Self {
        Self {
            refuse_prefix: Some(prefix),
            ..Self::new()
        }
    }

    fn statements(&self) -> Vec<String> {
        self.executed.lock().unwrap().clone()
    }

    /// The statements with each INSERT cut down to its head, so an order
    /// assertion does not repeat the rows.
    fn shape(&self) -> Vec<String> {
        self.statements()
            .into_iter()
            .map(|s| match s.starts_with("INSERT") {
                true => "INSERT".to_string(),
                false => s,
            })
            .collect()
    }
}

#[async_trait]
impl ImportSink for RecordingSink {
    async fn execute(&self, sql: &str) -> Result<(), String> {
        self.executed.lock().unwrap().push(sql.to_string());
        if self.refuse_prefix.is_some_and(|p| sql.starts_with(p)) {
            return Err(format!("stand-in refused {sql}"));
        }
        if self.refuse_rollback && sql == "ROLLBACK" {
            return Err("stand-in refused ROLLBACK".into());
        }
        self.inner.execute(sql).await
    }

    async fn count(&self, sql: &str) -> Result<u64, String> {
        self.counted.lock().unwrap().push(sql.to_string());
        if self.refuse_count {
            return Err("stand-in refused the count".into());
        }
        self.inner.count(sql).await
    }
}

#[tokio::test]
async fn a_fail_load_sends_its_statements_in_this_order() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::new();
    load(&sink, &orders(&dir, IfExists::Fail)).await.unwrap();
    assert_eq!(
        sink.shape(),
        [
            "BEGIN",
            "CREATE SCHEMA IF NOT EXISTS \"main\"",
            "CREATE SCHEMA IF NOT EXISTS \"orders\"",
            "CREATE TABLE \"main\".\"orders\" (\"id\" BIGINT, \"amount\" DOUBLE, \"ordered_on\" DATE, \"note\" VARCHAR)",
            "INSERT",
            "CREATE VIEW \"main\".\"orders.csv\" AS SELECT * FROM \"main\".\"orders\"",
            "CREATE VIEW \"orders\".\"csv\" AS SELECT * FROM \"main\".\"orders\"",
            "COMMIT",
        ]
    );
    // Fail asks once whether the table exists, before BEGIN.
    assert_eq!(
        *sink.counted.lock().unwrap(),
        [exists_sql(&TableRef::main("orders"))]
    );
}

#[tokio::test]
async fn a_replace_load_drops_the_views_then_the_table_before_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::new();
    load(&sink, &orders(&dir, IfExists::Replace)).await.unwrap();
    let shape = sink.shape();
    assert_eq!(
        shape[..8],
        [
            "BEGIN",
            "CREATE SCHEMA IF NOT EXISTS \"main\"",
            "CREATE SCHEMA IF NOT EXISTS \"orders\"",
            "DROP VIEW IF EXISTS \"main\".\"orders.csv\"",
            "DROP VIEW IF EXISTS \"orders\".\"csv\"",
            "DROP TABLE IF EXISTS \"main\".\"orders\"",
            "CREATE TABLE \"main\".\"orders\" (\"id\" BIGINT, \"amount\" DOUBLE, \"ordered_on\" DATE, \"note\" VARCHAR)",
            "INSERT",
        ]
    );
    assert_eq!(shape.last().unwrap(), "COMMIT");
    assert!(
        sink.counted.lock().unwrap().is_empty(),
        "Replace does not ask whether the table exists"
    );
}

/// DuckLake has no indexes, and one table with a key makes its writer go
/// inert: nothing the import path sends may carry one.
#[tokio::test]
async fn no_statement_the_import_sends_declares_an_index_or_a_key() {
    let dir = tempfile::tempdir().unwrap();
    for if_exists in [IfExists::Fail, IfExists::Replace] {
        let sink = RecordingSink::new();
        load(&sink, &orders(&dir, if_exists)).await.unwrap();
        let mut all = sink.statements();
        all.extend(sink.counted.lock().unwrap().clone());
        assert!(all.len() > 5);
        for statement in all {
            let upper = statement.to_ascii_uppercase();
            // An INSERT carries the file's values; its head is the SQL.
            let head = upper.split(" FROM (VALUES").next().unwrap();
            for banned in ["CREATE INDEX", "CREATE UNIQUE", "PRIMARY KEY", "UNIQUE"] {
                assert!(!head.contains(banned), "{banned} in: {statement}");
            }
        }
    }
    // The same on the failure path: a rollback adds nothing of the kind.
    let sink = RecordingSink::refusing("INSERT");
    load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    for statement in sink.statements() {
        let upper = statement.to_ascii_uppercase();
        assert!(!upper.contains("PRIMARY KEY") && !upper.contains("UNIQUE"));
        assert!(!upper.contains("CREATE INDEX"), "{statement}");
    }
}

/// A transaction is the only thing the load opens, and it closes it: nothing
/// else that outlives a statement on a pooled connection.
#[tokio::test]
async fn the_load_sends_nothing_that_outlives_a_statement() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::new();
    load(&sink, &orders(&dir, IfExists::Replace)).await.unwrap();
    for statement in sink.statements() {
        let upper = statement.to_ascii_uppercase();
        for banned in ["SET ", "USE ", "ATTACH", "TEMP"] {
            assert!(
                !upper.starts_with(banned) && !upper.contains(&format!("CREATE {banned}")),
                "{statement}"
            );
        }
    }
}

#[tokio::test]
async fn a_header_only_file_creates_an_empty_table_and_sends_no_insert() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "h.csv", b"a,b\n");
    let file = ImportFile::named_like_a_file_database(path, "h.csv", IfExists::Fail).unwrap();
    let sink = RecordingSink::new();
    let outcome = load(&sink, &file).await.unwrap();
    assert_eq!(outcome.rows, 0);
    assert_eq!(outcome.columns.len(), 2);
    assert!(sink.shape().iter().all(|s| s != "INSERT"));
    assert_eq!(sink.shape().last().unwrap(), "COMMIT");
    assert!(sink.inner.table_exists("main", "h"));
}

/// DuckDB reads a zero-byte CSV as one VARCHAR column named `column0`, so the
/// "file has no columns" refusal is not reachable from a real file; the load
/// creates an empty table.
#[tokio::test]
async fn a_zero_byte_csv_loads_as_an_empty_one_column_table() {
    let dir = tempfile::tempdir().unwrap();
    let path = write(&dir, "e.csv", b"");
    let file = ImportFile::named_like_a_file_database(path, "e.csv", IfExists::Fail).unwrap();
    let sink = RecordingSink::new();
    let outcome = load(&sink, &file).await.unwrap();
    assert_eq!(outcome.rows, 0);
    assert_eq!(
        outcome.columns,
        [ImportedColumn {
            name: "column0".into(),
            data_type: "VARCHAR".into()
        }]
    );
    assert!(sink.shape().iter().all(|s| s != "INSERT"));
}

#[tokio::test]
async fn a_refused_exists_check_is_a_load_error_before_begin() {
    let dir = tempfile::tempdir().unwrap();
    let mut sink = RecordingSink::new();
    sink.refuse_count = true;
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ImportError::Load(m) if m == "stand-in refused the count"),
        "{err}"
    );
    assert!(sink.statements().is_empty());
}

#[tokio::test]
async fn a_refused_begin_is_a_load_error_with_no_rollback() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::refusing("BEGIN");
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ImportError::Load(m) if m == "stand-in refused BEGIN"),
        "{err}"
    );
    assert_eq!(sink.statements(), ["BEGIN"]);
}

#[tokio::test]
async fn a_refused_create_table_rolls_back_and_sends_no_row() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::refusing("CREATE TABLE");
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(matches!(err, ImportError::Load(_)), "{err}");
    let shape = sink.shape();
    assert_eq!(shape.last().unwrap(), "ROLLBACK");
    assert!(shape.iter().all(|s| s != "INSERT" && s != "COMMIT"));
}

#[tokio::test]
async fn a_refused_alias_view_rolls_back_the_table_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::refusing("CREATE VIEW");
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ImportError::Load(m) if m.starts_with("stand-in refused CREATE VIEW")),
        "{err}"
    );
    let shape = sink.shape();
    // The first view is refused, so the second is never tried.
    assert_eq!(
        shape
            .iter()
            .filter(|s| s.starts_with("CREATE VIEW"))
            .count(),
        1
    );
    assert_eq!(shape.last().unwrap(), "ROLLBACK");
    assert!(shape.iter().all(|s| s != "COMMIT"));
    assert!(!sink.inner.table_exists("main", "orders"));
}

#[tokio::test]
async fn a_refused_commit_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let sink = RecordingSink::refusing("COMMIT");
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ImportError::Load(m) if m == "stand-in refused COMMIT"),
        "{err}"
    );
    let shape = sink.shape();
    assert_eq!(&shape[shape.len() - 2..], ["COMMIT", "ROLLBACK"]);
}

#[tokio::test]
async fn a_failed_rollback_does_not_replace_the_load_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut sink = RecordingSink::refusing("INSERT");
    sink.refuse_rollback = true;
    let err = load(&sink, &orders(&dir, IfExists::Fail))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ImportError::Load(m) if m.starts_with("stand-in refused INSERT")),
        "{err}"
    );
    assert_eq!(sink.shape().last().unwrap(), "ROLLBACK");
}

#[tokio::test]
async fn a_failed_replace_keeps_the_old_table() {
    let dir = tempfile::tempdir().unwrap();
    let sink = DuckSink::new();
    load(&sink, &orders(&dir, IfExists::Replace)).await.unwrap();
    // The stand-in shares one connection, so the old table is the check.
    let mut failing = RecordingSink::refusing("INSERT");
    failing.inner = sink;
    let path = write(
        &dir,
        "second.csv",
        b"id,amount,ordered_on,note\n9,1,2024-01-01,x\n",
    );
    let again =
        ImportFile::named_like_a_file_database(path, "orders.csv", IfExists::Replace).unwrap();
    load(&failing, &again).await.unwrap_err();
    assert_eq!(
        failing
            .inner
            .scalar("SELECT CAST(count(*) AS VARCHAR) FROM orders"),
        "3"
    );
    assert_eq!(
        failing
            .inner
            .scalar("SELECT CAST(count(*) AS VARCHAR) FROM orders.csv"),
        "3"
    );
}

#[tokio::test]
async fn an_alias_in_a_reserved_schema_is_refused_before_anything_runs() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = orders(&dir, IfExists::Fail);
    file.aliases.push(TableRef::new("preview_x", "orders"));
    let sink = RecordingSink::new();
    let err = load(&sink, &file).await.unwrap_err();
    assert!(matches!(err, ImportError::InvalidName(_)), "{err}");
    assert!(sink.statements().is_empty() && sink.counted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn batches_are_cut_by_size_as_well_as_by_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut csv = String::from("n\n");
    for i in 0..6 {
        csv.push_str(&format!("{i}\n"));
    }
    let path = write(&dir, "sz.csv", csv.as_bytes());
    let file = ImportFile::named_like_a_file_database(path, "sz.csv", IfExists::Fail).unwrap();
    let sink = RecordingSink::new();
    let outcome = load_with(
        &sink,
        &file,
        Batching {
            max_bytes: 1,
            max_rows: usize::MAX,
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.rows, 6);
    assert_eq!(sink.shape().iter().filter(|s| *s == "INSERT").count(), 6);
}

#[tokio::test]
async fn the_outcome_names_the_table_its_aliases_and_columns() {
    let dir = tempfile::tempdir().unwrap();
    let file = orders(&dir, IfExists::Fail);
    let outcome = load(&DuckSink::new(), &file).await.unwrap();
    assert_eq!(outcome.table, file.target);
    assert_eq!(outcome.aliases, file.aliases);
    assert_eq!(outcome.columns.len(), 4);
}
