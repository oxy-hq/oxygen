//! Opening the DuckDB kinds that are not a directory of files, each under the
//! name a person knows it by. A directory is "DuckDB" and answers questions;
//! these have no read-only path, and refusing them as "DuckDB" would say the
//! one that works does not.

use agentic_core::connector::config::{DuckDbRawConfig, DuckDbUrlConfig};
use duckdb::{AccessMode, Connection};

use super::DuckDbConnector;
use crate::connector::ConnectorError;

pub(crate) fn from_statements(c: &DuckDbRawConfig) -> Result<DuckDbConnector, ConnectorError> {
    // A connector's own database: transient (`oxy_duckdb_limits`).
    let conn = oxy_duckdb_limits::open_in_memory_transient()
        .map_err(|e| ConnectorError::ConnectionError(e.to_string()))?;
    for stmt in &c.init_statements {
        conn.execute_batch(stmt)
            .map_err(|e| ConnectorError::query_failed(c.redact(stmt), c.redact(&e.to_string())))?;
    }
    Ok(DuckDbConnector::new(conn).named(of_init(&c.init_statements)))
}

pub(crate) fn from_url(c: &DuckDbUrlConfig) -> Result<DuckDbConnector, ConnectorError> {
    // Bounded as every server-side DuckDB is (`oxy_duckdb_limits`).
    let config = oxy_duckdb_limits::config().and_then(|config| match c.read_only {
        true => config.access_mode(AccessMode::ReadOnly),
        false => Ok(config),
    });
    let conn = config
        .and_then(|config| Connection::open_with_flags(&c.url, config))
        .map_err(|e| ConnectorError::ConnectionError(c.redact(&e.to_string())))?;
    Ok(DuckDbConnector::new(conn).named(of_url(&c.url)))
}

/// A database opened by URL: MotherDuck, or a local database file.
fn of_url(url: &str) -> &'static str {
    match url.starts_with("md:") {
        true => "MotherDuck",
        false => "file DuckDB",
    }
}

/// An in-memory database whose statements attach the data: DuckLake, or the
/// S3 mirror of a workspace's files.
fn of_init(statements: &[String]) -> &'static str {
    let attaches_ducklake = |s: &String| s.to_ascii_lowercase().contains("ducklake");
    match statements.iter().any(attaches_ducklake) {
        true => "DuckLake",
        false => "DuckDB on S3",
    }
}

#[cfg(test)]
mod tests {
    use agentic_core::connector::config::ConnectorConfig;

    use super::*;

    #[test]
    fn a_kind_is_named_for_what_it_is() {
        assert_eq!(of_url("md:sales?motherduck_token=t"), "MotherDuck");
        let attach = "ATTACH 'ducklake:postgres:host=h' AS lake".to_string();
        assert_eq!(of_init(&[attach]), "DuckLake");
        assert_eq!(
            of_init(&["SET s3_region='us-west-2'".into()]),
            "DuckDB on S3"
        );
    }

    /// The names reach the connector a refusal reads them from.
    #[test]
    fn a_built_connector_carries_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let url = dir.path().join("a.duckdb").display().to_string();
        let file = ConnectorConfig::DuckDbUrl(DuckDbUrlConfig {
            url,
            read_only: false,
        });
        let mirror = ConnectorConfig::DuckDbRaw(DuckDbRawConfig {
            init_statements: vec!["SELECT 1".into()],
            secret_values: Vec::new(),
        });
        for (config, name) in [(file, "file DuckDB"), (mirror, "DuckDB on S3")] {
            let built = crate::build_connector(config).expect("opens");
            assert_eq!(built.product_name(), name);
            assert!(!built.supports_read_only());
        }
    }
}
