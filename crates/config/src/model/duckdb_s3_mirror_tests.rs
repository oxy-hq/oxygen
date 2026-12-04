//! [`build_s3_mirror_sql`]'s statements for each mirror shape. These ran in
//! `oxy`'s DuckDB connector module, beside the pool, until domain S7-4b moved
//! the pool to `agentic-connector`; they test this crate's function, so they
//! moved here instead.

use super::{DuckDbS3Mirror, DuckDbS3Table, build_s3_mirror_sql};

#[test]
fn s3_mirror_local_mode_builds_httpfs_secret_and_views() {
    let mirror = DuckDbS3Mirror {
        bucket: "my-bucket".into(),
        region: Some("us-west-2".into()),
        endpoint_url: None,
        tables: vec![
            DuckDbS3Table {
                table: "orders".into(),
                key: "ws/duckdb/orders.parquet".into(),
                format: "parquet".into(),
            },
            DuckDbS3Table {
                table: "events".into(),
                key: "ws/duckdb/events.csv".into(),
                format: "csv".into(),
            },
        ],
        attach_key: None,
    };
    let sql = build_s3_mirror_sql(&mirror);
    assert!(sql.contains(&"INSTALL httpfs".to_string()));
    assert!(sql.contains(&"LOAD httpfs".to_string()));
    assert!(
        sql.iter()
            .any(|s| s.contains("CREATE OR REPLACE SECRET duckdb_mirror_s3")
                && s.contains("PROVIDER credential_chain")
                && s.contains("REGION 'us-west-2'"))
    );
    assert!(sql.iter().any(|s| s.contains("CREATE OR REPLACE VIEW")
        && s.contains("orders")
        && s.contains("read_parquet('s3://my-bucket/ws/duckdb/orders.parquet')")));
    assert!(sql.iter().any(|s| s.contains("CREATE OR REPLACE VIEW")
        && s.contains("events")
        && s.contains("read_csv_auto('s3://my-bucket/ws/duckdb/events.csv')")));
    // Filename-qualified views so the semantic model's `FROM orders.parquet`
    // / `FROM events.csv` (which DuckDB parses as schema.table) resolve to the
    // mirrored data — local mode gets this from file_search_path; the fleet
    // can't, so register `"<stem>"."<ext>"` explicitly.
    assert!(
        sql.iter()
            .any(|s| s == "CREATE SCHEMA IF NOT EXISTS \"orders\""),
        "missing schema for orders: {sql:?}"
    );
    assert!(
        sql.iter().any(
            |s| s.contains("CREATE OR REPLACE VIEW \"orders\".\"parquet\"")
                && s.contains("read_parquet('s3://my-bucket/ws/duckdb/orders.parquet')")
        ),
        "missing filename-qualified view for orders.parquet: {sql:?}"
    );
    assert!(
        sql.iter()
            .any(|s| s == "CREATE SCHEMA IF NOT EXISTS \"events\""),
        "missing schema for events: {sql:?}"
    );
    assert!(
        sql.iter()
            .any(|s| s.contains("CREATE OR REPLACE VIEW \"events\".\"csv\"")
                && s.contains("read_csv_auto('s3://my-bucket/ws/duckdb/events.csv')")),
        "missing filename-qualified view for events.csv: {sql:?}"
    );
    // Local mode never attaches a remote database.
    assert!(!sql.iter().any(|s| s.contains("ATTACH")));
}

#[test]
fn s3_mirror_file_mode_attaches_read_only() {
    let mirror = DuckDbS3Mirror {
        bucket: "b".into(),
        region: None,
        endpoint_url: None,
        tables: vec![],
        attach_key: Some("ws/duckdb/data.duckdb".into()),
    };
    let sql = build_s3_mirror_sql(&mirror);
    assert!(
        sql.iter()
            .any(|s| s == "ATTACH 's3://b/ws/duckdb/data.duckdb' AS mirror (READ_ONLY)")
    );
    assert!(sql.contains(&"USE mirror".to_string()));
}

#[test]
fn s3_mirror_custom_endpoint_uses_path_style() {
    let mirror = DuckDbS3Mirror {
        bucket: "b".into(),
        region: Some("us-east-1".into()),
        endpoint_url: Some("http://localhost:9000".into()),
        tables: vec![],
        attach_key: None,
    };
    let sql = build_s3_mirror_sql(&mirror);
    // The ENDPOINT must be host[:port] with NO scheme — DuckDB prepends
    // http(s):// from USE_SSL. Passing the scheme yields `http://http://…`,
    // which fails to resolve and silently drops the connector.
    assert!(
        sql.iter().any(|s| s.contains("ENDPOINT 'localhost:9000'")
            && s.contains("URL_STYLE 'path'")
            && s.contains("USE_SSL false")),
        "expected scheme-stripped endpoint, got: {sql:?}"
    );
    assert!(
        !sql.iter().any(|s| s.contains("ENDPOINT 'http://")),
        "endpoint must not carry a scheme: {sql:?}"
    );
}

#[test]
fn s3_mirror_https_endpoint_strips_scheme_and_enables_ssl() {
    let mirror = DuckDbS3Mirror {
        bucket: "b".into(),
        region: Some("us-east-1".into()),
        endpoint_url: Some("https://minio.example.com/".into()),
        tables: vec![],
        attach_key: None,
    };
    let sql = build_s3_mirror_sql(&mirror);
    assert!(
        sql.iter()
            .any(|s| s.contains("ENDPOINT 'minio.example.com'") && s.contains("USE_SSL true")),
        "https endpoint should strip scheme + trailing slash and enable SSL: {sql:?}"
    );
}
