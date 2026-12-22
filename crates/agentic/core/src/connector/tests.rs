/// Whatever a caller hands a `ConnectorError`, no rendering of it — the
/// fields handlers return, `Display`, `Debug` — repeats a credential.
#[test]
fn a_connector_error_never_repeats_a_credential() {
    let attach = "ATTACH 'ducklake:postgres:user=ducklake password=synthetic-Pa55 \
                  host=db.internal dbname=catalog' AS ducklake";
    let errors = [
        ConnectorError::query_failed(attach, format!("Parser Error: near {attach}")),
        ConnectorError::QueryFailed(QueryFailedDetails {
            sql: attach.to_string(),
            message: "x".into(),
            ..Default::default()
        }),
        ConnectorError::ConnectionError("postgres://u:synthetic-Pa55@db.internal/x".into()),
        ConnectorError::Other(format!("could not open: {attach}")),
    ];
    for err in &errors {
        for shown in [err.to_string(), format!("{err:?}")] {
            assert!(!shown.contains("Pa55"), "{shown}");
            assert!(shown.contains("db.internal"), "the host is kept: {shown}");
        }
    }
    let ConnectorError::QueryFailed(d) = &errors[0] else {
        unreachable!()
    };
    assert!(
        !d.sql.contains("Pa55") && !d.message.contains("Pa55"),
        "{d:?}"
    );
}
use super::*;

#[test]
fn normalize_sql_strips_trailing_semicolon() {
    assert_eq!(normalize_sql("SELECT 1;"), "SELECT 1");
    assert_eq!(normalize_sql("SELECT 1 ;"), "SELECT 1");
    assert_eq!(normalize_sql("SELECT 1;\n"), "SELECT 1");
    assert_eq!(normalize_sql("SELECT 1"), "SELECT 1");
    assert_eq!(normalize_sql("SELECT 1\nLIMIT 100;"), "SELECT 1\nLIMIT 100");
}

#[test]
fn plan_first_row_splits_a_script_like_execute_query() {
    let plan = plan_first_row("SET x = 1; SELECT max(ts) FROM t;", |s| {
        first_row_probe_sql(s, "")
    });
    assert_eq!(plan.side_effects, vec!["SET x = 1"]);
    assert_eq!(
        plan.probe.as_deref(),
        Some("SELECT * FROM (\nSELECT max(ts) FROM t\n) LIMIT 1")
    );
}

#[test]
fn plan_first_row_runs_a_no_rows_final_statement_and_probes_nothing() {
    let plan = plan_first_row("SELECT 1; CREATE INDEX i ON t (c);", |s| s.to_string());
    assert_eq!(
        plan.side_effects,
        vec!["SELECT 1", "CREATE INDEX i ON t (c)"]
    );
    assert_eq!(plan.probe, None);
    assert_eq!(plan_first_row("", |s| s.to_string()).probe, None);
}

#[test]
fn plan_first_row_leaves_a_single_statement_raw_when_not_wrapping() {
    let plan = plan_first_row("SELECT ts FROM t ORDER BY ts DESC", |s| s.to_string());
    assert!(plan.side_effects.is_empty());
    assert_eq!(
        plan.probe.as_deref(),
        Some("SELECT ts FROM t ORDER BY ts DESC")
    );
}

#[test]
fn first_row_probe_sql_wraps_limits_and_survives_a_trailing_comment() {
    assert_eq!(
        first_row_probe_sql("SELECT 1;", ""),
        "SELECT * FROM (\nSELECT 1\n) LIMIT 1"
    );
    assert_eq!(
        first_row_probe_sql("SELECT 1", " AS _q"),
        "SELECT * FROM (\nSELECT 1\n) AS _q LIMIT 1"
    );
    // The paren is on its own line, so the comment ends before it.
    let sql = first_row_probe_sql("SELECT 1 -- latest", "");
    assert_eq!(sql, "SELECT * FROM (\nSELECT 1 -- latest\n) LIMIT 1");
    assert!(sql.lines().last().unwrap().starts_with(')'));
}

#[test]
fn wrappable_select_is_narrower_than_returning() {
    // The only statements safe to wrap as a derived table.
    assert!(is_wrappable_select("SELECT 1"));
    assert!(is_wrappable_select(
        "  with t as (select 1) select * from t"
    ));
    assert!(is_wrappable_select("-- pick\nSELECT 1"));
    assert!(is_wrappable_select("/* c */ SELECT 1"));

    // Returning, but NOT valid as a derived table — wrapping would be a
    // parse error, so these must be excluded even though
    // `is_returning_statement` accepts them.
    for s in [
        "SHOW TABLES",
        "DESCRIBE t",
        "DESC t",
        "PRAGMA database_list",
        "EXPLAIN SELECT 1",
        "SUMMARIZE t",
        "CALL pragma_version()",
        "PIVOT t ON x USING sum(y)",
        "UNPIVOT t ON a, b",
        "TABLE t",
        "FROM t",
        "VALUES (1), (2)",
    ] {
        assert!(is_returning_statement(s), "precondition: {s} is returning");
        assert!(!is_wrappable_select(s), "{s} must not be wrappable");
    }

    // DDL/DML are neither returning nor wrappable.
    for s in [
        "CREATE TABLE t (a INT)",
        "INSERT INTO t VALUES (1)",
        "SET x = 1",
    ] {
        assert!(!is_wrappable_select(s), "{s} must not be wrappable");
    }
}

#[test]
fn result_cap_exceeded_on_rows_or_bytes() {
    let cap = ResultCap {
        max_rows: 10,
        max_bytes: 1_000,
    };
    assert!(!cap.exceeded(9, 999));
    assert!(cap.exceeded(10, 0), "row bound trips");
    assert!(cap.exceeded(0, 1_000), "byte bound trips");
    assert!(cap.exceeded(10, 1_000));
}

#[test]
fn result_cap_default_is_the_clickhouse_floor() {
    let cap = ResultCap::default();
    assert_eq!(cap.max_bytes, 256 * 1024 * 1024);
    assert_eq!(cap.max_rows, 1_000_000);
}

#[test]
fn estimate_row_bytes_sums_cell_sizes() {
    let row = vec![
        TypedValue::Int64(1),             // 8
        TypedValue::Text("hello".into()), // 5
        TypedValue::Null,                 // 1
        TypedValue::Bytes(vec![0u8; 16]), // 16
    ];
    assert_eq!(estimate_row_bytes(&row), 8 + 5 + 1 + 16);
}

#[tokio::test]
async fn guard_row_stream_stops_at_row_cap_and_flags() {
    use futures::StreamExt;
    let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> =
        (0..100).map(|i| Ok(vec![TypedValue::Int64(i)])).collect();
    let inner: BoxedRowStream = Box::pin(futures::stream::iter(rows));
    let cap = ResultCap {
        max_rows: 3,
        max_bytes: u64::MAX,
    };
    let flag = Arc::new(AtomicBool::new(false));
    let mut guarded = guard_row_stream(inner, cap, flag.clone());

    let mut count = 0;
    while let Some(item) = guarded.next().await {
        item.unwrap();
        count += 1;
    }
    assert_eq!(count, 3, "stops at the row cap (keeps the boundary row)");
    assert!(flag.load(Ordering::Relaxed), "flags truncation");
}

#[tokio::test]
async fn guard_row_stream_passes_through_under_cap() {
    use futures::StreamExt;
    let rows: Vec<Result<Vec<TypedValue>, TypedRowError>> =
        (0..5).map(|i| Ok(vec![TypedValue::Int64(i)])).collect();
    let inner: BoxedRowStream = Box::pin(futures::stream::iter(rows));
    let flag = Arc::new(AtomicBool::new(false));
    let mut guarded = guard_row_stream(inner, ResultCap::default(), flag.clone());

    let mut count = 0;
    while let Some(item) = guarded.next().await {
        item.unwrap();
        count += 1;
    }
    assert_eq!(count, 5);
    assert!(
        !flag.load(Ordering::Relaxed),
        "no truncation when fully under the cap"
    );
}

#[test]
fn split_single_statement_no_split() {
    assert_eq!(split_sql_statements("SELECT 1"), vec!["SELECT 1"]);
    assert_eq!(split_sql_statements("SELECT 1;"), vec!["SELECT 1"]);
    assert_eq!(split_sql_statements("  SELECT 1 ;  \n"), vec!["SELECT 1"]);
}

#[test]
fn split_multi_statement() {
    let s = split_sql_statements(
        "CREATE TABLE t (a INT);\nCREATE INDEX i ON t (a);\nSELECT 'done' AS status;",
    );
    assert_eq!(
        s,
        vec![
            "CREATE TABLE t (a INT)",
            "CREATE INDEX i ON t (a)",
            "SELECT 'done' AS status",
        ]
    );
}

#[test]
fn split_ignores_semicolons_in_literals_and_comments() {
    // Semicolons inside string literals, quoted identifiers, and
    // comments must NOT split. Leading comments are preserved as part
    // of the following statement (harmless to every SQL parser, and
    // safer than rewriting the user's SQL).
    let s = split_sql_statements(
        "INSERT INTO t VALUES ('a;b', 'c''; still');\n\
         -- a comment with ; semicolon\n\
         /* block ; comment */\n\
         SELECT col AS \"weird;name\";",
    );
    assert_eq!(s.len(), 2);
    assert_eq!(s[0], "INSERT INTO t VALUES ('a;b', 'c''; still')");
    assert!(s[1].ends_with("SELECT col AS \"weird;name\""));
    assert!(is_returning_statement(&s[1]));
}

#[test]
fn split_ignores_semicolons_in_dollar_quotes() {
    let s = split_sql_statements(
        "CREATE FUNCTION f() RETURNS int AS $$ BEGIN; RETURN 1; END; $$ LANGUAGE plpgsql;\n\
         SELECT f();",
    );
    assert_eq!(s.len(), 2);
    assert!(s[0].contains("BEGIN; RETURN 1; END;"));
    assert_eq!(s[1], "SELECT f()");
}

/// `$` inside an identifier is part of it (Postgres, DuckDB), so a name
/// like `x$y$` does not open a dollar quote that swallows the statements
/// after it.
#[test]
fn split_reads_a_dollar_inside_a_name_as_part_of_it() {
    let s = split_sql_statements("SELECT 1 AS x$y$; DROP TABLE t; SELECT 1 AS x$y$");
    assert_eq!(s, ["SELECT 1 AS x$y$", "DROP TABLE t", "SELECT 1 AS x$y$"]);
    // A quote that opens where a token starts still does.
    let s = split_sql_statements("SELECT $y$a; b$y$ AS s; SELECT 2");
    assert_eq!(s, ["SELECT $y$a; b$y$ AS s", "SELECT 2"]);
}

#[test]
fn split_drops_trailing_and_blank_segments() {
    assert_eq!(
        split_sql_statements("SELECT 1;;\n  ;\n-- trailing comment\n"),
        vec!["SELECT 1"]
    );
    assert_eq!(split_sql_statements("   ;  ; "), Vec::<String>::new());
}

#[test]
fn returning_statement_classification() {
    assert!(is_returning_statement("SELECT 1"));
    assert!(is_returning_statement(
        "  with x as (select 1) select * from x"
    ));
    assert!(is_returning_statement(
        "-- lead\n/* c */ FROM my_table SELECT *"
    ));
    assert!(is_returning_statement("VALUES (1),(2)"));
    assert!(is_returning_statement("summarize my_table"));
    assert!(!is_returning_statement("CREATE TABLE t (a INT)"));
    assert!(!is_returning_statement("INSERT INTO t VALUES (1)"));
    assert!(!is_returning_statement("CREATE INDEX i ON t (a)"));
    assert!(!is_returning_statement("SET search_path = 'x'"));
}

#[test]
fn plan_single_vs_multi() {
    let single = plan_sql_script("SELECT 1;");
    assert!(!single.is_multi_statement());
    assert_eq!(single.prefix, Vec::<String>::new());
    assert_eq!(single.final_stmt, "SELECT 1");

    let multi = plan_sql_script(
        "CREATE TABLE t (a INT);\nCREATE INDEX i ON t (a);\nSELECT 'ready' AS status;",
    );
    assert!(multi.is_multi_statement());
    assert_eq!(
        multi.prefix,
        vec!["CREATE TABLE t (a INT)", "CREATE INDEX i ON t (a)"]
    );
    assert_eq!(multi.final_stmt, "SELECT 'ready' AS status");
}

#[test]
fn plan_empty_input_falls_back() {
    let p = plan_sql_script("   ");
    assert!(!p.is_multi_statement());
    assert_eq!(p.final_stmt, "");
}
