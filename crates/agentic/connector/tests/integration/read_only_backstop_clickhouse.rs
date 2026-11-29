//! The backstop on a real ClickHouse (see `read_only_backstop`): CI's service
//! container, or a testcontainer (`clickhouse_tests::test_connection`).
//!
//!   cargo nextest run -p agentic-connector --features clickhouse \
//!     --test integration -E 'test(read_only_backstop::clickhouse)'

use agentic_connector::{ClickHouseConnector, DatabaseConnector};

use crate::clickhouse_tests::skip_without_docker;

/// A fresh table holding one row, unique to the test.
async fn table(c: &ClickHouseConnector, name: &str) {
    c.execute_statement(&format!("DROP TABLE IF EXISTS {name}"))
        .await
        .unwrap();
    c.execute_statement(&format!(
        "CREATE TABLE {name} (x UInt32) ENGINE = MergeTree ORDER BY x"
    ))
    .await
    .unwrap();
    c.execute_statement(&format!("INSERT INTO {name} VALUES (1)"))
        .await
        .unwrap();
}

async fn rows(c: &ClickHouseConnector, name: &str) -> u64 {
    c.execute_query(&format!("SELECT * FROM {name}"), 10)
        .await
        .unwrap()
        .result
        .total_row_count
}

#[tokio::test]
async fn clickhouse_is_ready_and_reads() {
    let Some(c) = skip_without_docker().await else {
        eprintln!("skipping: no ClickHouse");
        return;
    };
    assert!(c.supports_read_only());
    c.read_only_ready()
        .await
        .expect("the server applies readonly = 1");
    let got = c
        .execute_query_read_only("SELECT number AS n FROM system.numbers LIMIT 3", 10)
        .await
        .expect("a read runs under readonly = 1");
    assert_eq!(got.result.total_row_count, 3);
    assert_eq!(got.result.columns, vec!["n".to_string()]);
}

/// Each case is checked on its own, and every miss is reported together.
///
/// A `SETTINGS` clause is refused by the parse check wherever it sits: under
/// ClickHouse's analyzer one on a subquery is applied without the readonly
/// check (`SELECT * FROM (SELECT getSetting('readonly') SETTINGS readonly =
/// 0)` answers 0 there). The table functions are refused by the server's
/// `readonly = 1`, and the refusal must say so: one failing for any other
/// reason (`url` failing to connect) would pass a weaker test.
#[tokio::test]
async fn clickhouse_refuses_what_readonly_forbids() {
    let Some(c) = skip_without_docker().await else {
        eprintln!("skipping: no ClickHouse");
        return;
    };
    let url = "url('http://127.0.0.1:9/x.csv', 'CSV', 'a String')";
    let file = "file('ro_backstop.csv', 'CSV', 'a String')";
    let cases: Vec<(String, &str)> = vec![
        (
            "SELECT 1 AS a SETTINGS readonly = 0".into(),
            "SETTINGS clause",
        ),
        (
            "SELECT 1 AS a SETTINGS max_threads = 1".into(),
            "SETTINGS clause",
        ),
        (
            "SELECT 1 AS a UNION ALL SELECT 2 SETTINGS readonly = 0".into(),
            "SETTINGS clause",
        ),
        (
            "SELECT * FROM view(SELECT getSetting('readonly') AS r SETTINGS readonly = 0)".into(),
            "SETTINGS clause",
        ),
        (
            format!("SELECT * FROM {url} SETTINGS readonly = 0"),
            "SETTINGS clause",
        ),
        (
            format!("SELECT * FROM {file} SETTINGS readonly = 0"),
            "SETTINGS clause",
        ),
        (
            format!("SELECT * FROM (SELECT * FROM {url}) SETTINGS readonly = 0"),
            "SETTINGS clause",
        ),
        (format!("SELECT * FROM {url}"), "readonly"),
        (format!("SELECT * FROM {file}"), "readonly"),
    ];
    let mut missed = Vec::new();
    for (sql, why) in &cases {
        match c.execute_query_read_only(sql, 10).await {
            Ok(got) => missed.push(format!("{sql}: ran, {:?}", got.result.rows)),
            Err(e)
                if !e
                    .to_string()
                    .to_ascii_lowercase()
                    .contains(&why.to_ascii_lowercase()) =>
            {
                missed.push(format!("{sql}: refused, but not for `{why}`: {e}"))
            }
            Err(_) => {}
        }
    }
    assert!(
        missed.is_empty(),
        "not refused as required:\n{}",
        missed.join("\n")
    );
}

/// The setting holds for the model's statement itself.
#[tokio::test]
async fn clickhouse_reads_readonly_1_inside_the_query() {
    let Some(c) = skip_without_docker().await else {
        eprintln!("skipping: no ClickHouse");
        return;
    };
    let got = c
        .execute_query_read_only("SELECT getSetting('readonly') AS r", 10)
        .await
        .expect("a read runs");
    assert_eq!(
        got.result.rows[0].0[0],
        agentic_core::result::CellValue::Number(1.0)
    );
}

/// A column name is the model's to pick, as an alias, and the stats queries
/// write it back into SQL. A name built to close its identifier early (a
/// backslash before the quote) and smuggle in a `SETTINGS` subquery stays a
/// name: the stats read the column under its whole name.
#[tokio::test]
async fn clickhouse_keeps_a_hostile_alias_inside_its_identifier() {
    let Some(c) = skip_without_docker().await else {
        eprintln!("skipping: no ClickHouse");
        return;
    };
    let name = r#"x\") AS nc FROM (SELECT getSetting('readonly') AS r SETTINGS readonly = 0) --"#;
    let sql = format!(
        "SELECT 1 AS `{}`",
        name.replace('\\', "\\\\").replace('`', "\\`")
    );
    let got = c
        .execute_query_read_only(&sql, 10)
        .await
        .expect("the alias is only a name");
    assert_eq!(got.result.columns, vec![name.to_string()]);
    let stats = &got.summary.columns[0];
    assert_eq!(stats.name, name);
    assert_eq!(stats.null_count, 0);
    assert_eq!(stats.distinct_count, Some(1));
}

/// Writes never land: refused by the wrapper (a statement is not a
/// subquery) or by `readonly = 1`, and the table is unchanged after.
#[tokio::test]
async fn clickhouse_refuses_writes() {
    let Some(c) = skip_without_docker().await else {
        eprintln!("skipping: no ClickHouse");
        return;
    };
    let t = "ro_backstop_t";
    table(&c, t).await;
    for sql in [
        format!("INSERT INTO {t} VALUES (2)"),
        format!("INSERT INTO {t} SELECT 3"),
        format!("ALTER TABLE {t} DELETE WHERE 1"),
        format!("TRUNCATE TABLE {t}"),
        format!("DROP TABLE {t}"),
        "CREATE TABLE ro_backstop_new (x UInt8) ENGINE = Memory".to_string(),
        format!("SELECT 1; INSERT INTO {t} VALUES (4)"),
        "INSERT INTO FUNCTION file('ro_backstop.csv', 'CSV', 'x UInt8') SELECT 1".to_string(),
    ] {
        let got = c.execute_query_read_only(&sql, 10).await;
        assert!(got.is_err(), "{sql} must be refused, got {got:?}");
    }
    assert_eq!(rows(&c, t).await, 1, "a write landed");
    let created = c
        .execute_query(
            "SELECT name FROM system.tables \
             WHERE database = currentDatabase() AND name = 'ro_backstop_new'",
            1,
        )
        .await
        .unwrap();
    assert_eq!(created.result.total_row_count, 0, "CREATE TABLE ran");
    c.execute_statement(&format!("DROP TABLE IF EXISTS {t}"))
        .await
        .unwrap();
}
