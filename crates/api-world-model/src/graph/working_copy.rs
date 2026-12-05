//! Which database a query would need a workspace's working copy for
//! ([`first_needing_working_copy`]): the world model names it rather than
//! report it as empty. A database is *reachable from anywhere* when it can be
//! queried without the working copy: a remote warehouse, a DuckDB with a
//! compiler-made S3 mirror or a DuckLake, a key held in a secret. A raw local
//! DuckDB or a key file lives in the checkout, and only a pod holding it can
//! query it.
//!
//! It names a database for a query about to read it, and nothing else: whether
//! a pod can serve the whole workspace is `oxy_compile::pod_servability`'s,
//! which has no variant for a database (INC-174, INC-175). Here, beside its one
//! caller, since domain S2-f3; `oxy-surface-core`'s `pods::servability` before.

use oxy_config::model::{Database, DatabaseType, DuckDBOptions, SnowflakeAuthType};

/// True when querying `db` needs no workspace working copy on the serving node.
/// Exhaustive over `DatabaseType` (no wildcard) so a new database kind forces an
/// explicit serve-safety decision here rather than defaulting silently.
fn database_is_serve_safe(db: &Database) -> bool {
    match &db.database_type {
        // Remote / managed connectors: nothing lives on the local working copy.
        DatabaseType::Postgres(_)
        | DatabaseType::Redshift(_)
        | DatabaseType::Mysql(_)
        | DatabaseType::ClickHouse(_)
        | DatabaseType::DOMO(_)
        | DatabaseType::MotherDuck(_)
        | DatabaseType::Airhouse(_)
        | DatabaseType::AirhouseManaged(_)
        // Per-org OLTP: a remote managed Postgres, resolved from `oltp_tenants`.
        // Nothing about it lives on the working copy.
        | DatabaseType::PostgresManaged(_) => true,
        // DuckDB: serve-safe with a compiler-injected S3 mirror, or a natively
        // S3-backed DuckLake. A raw Local/File DuckDB without a mirror needs the
        // working tree's data files.
        DatabaseType::DuckDB(d) => {
            d.s3_mirror.is_some() || matches!(d.options, DuckDBOptions::DuckLake(_))
        }
        // BigQuery: `key_json_var` holds the key itself, so it is serve-safe
        // whatever else is set (it wins at runtime). `key_path` and
        // `key_path_var` both name a key file, which only the checkout has;
        // ambient credentials are serve-safe.
        DatabaseType::Bigquery(b) => {
            b.key_json_var.is_some() || (b.key_path.is_none() && b.key_path_var.is_none())
        }
        // Snowflake: a PrivateKey path is a local file; password, browser auth
        // and `private_key_var` (the key held in the secret store) are
        // serve-safe.
        DatabaseType::Snowflake(s) => !matches!(s.auth_type, SnowflakeAuthType::PrivateKey { .. }),
    }
}

/// The first database in scope that only a pod holding the working copy can
/// query, by name — `None` when every one in scope is reachable from anywhere.
///
/// `datasources` are the `datasource:` names a caller is about to query. A
/// `None` among them is a view that names no database: it may resolve to any,
/// so it puts every configured one in scope. A name `databases` does not list
/// is not this function's to judge; the query says so itself.
pub fn first_needing_working_copy<'a>(
    databases: &[Database],
    datasources: impl IntoIterator<Item = Option<&'a str>>,
) -> Option<String> {
    let mut every = false;
    let mut named = std::collections::HashSet::new();
    for datasource in datasources {
        match datasource {
            Some(name) => {
                named.insert(name);
            }
            None => every = true,
        }
    }
    databases
        .iter()
        .filter(|db| every || named.contains(db.name.as_str()))
        .find(|db| !database_is_serve_safe(db))
        .map(|db| db.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxy_config::model::DuckDB;

    fn database(entry: serde_json::Value) -> Database {
        serde_json::from_value(entry).expect("a database entry")
    }

    /// A remote Postgres, and a DuckDB whose data sits in the working copy.
    fn remote_and_local() -> Vec<Database> {
        vec![
            database(serde_json::json!({
                "name": "pg", "type": "postgres", "host": "db", "database": "d"
            })),
            database(serde_json::json!({ "name": "local", "type": "duckdb", "dataset": ".db/" })),
        ]
    }

    #[test]
    fn a_file_backed_database_about_to_be_queried_is_named() {
        assert_eq!(
            first_needing_working_copy(&remote_and_local(), [Some("local")]),
            Some("local".to_string())
        );
    }

    #[test]
    fn one_nobody_is_about_to_query_refuses_nothing() {
        let databases = remote_and_local();
        assert_eq!(first_needing_working_copy(&databases, [Some("pg")]), None);
        assert_eq!(
            first_needing_working_copy(&databases, Vec::<Option<&str>>::new()),
            None
        );
        // A name the config does not list is the query's own error to raise.
        assert_eq!(first_needing_working_copy(&databases, [Some("typo")]), None);
    }

    /// The refusal does not depend on how a connector happens to fail: a key
    /// file is a file in the checkout as much as a DuckDB dataset is.
    /// `key_path_var` is one too: the secret holds a path, not the key.
    #[test]
    fn a_key_file_database_is_named_and_a_secret_backed_one_is_not() {
        let databases = vec![
            database(serde_json::json!({
                "name": "bq_file", "type": "bigquery", "key_path": "key.json", "dataset": "d"
            })),
            database(serde_json::json!({
                "name": "bq_path_var", "type": "bigquery", "key_path_var": "BQ_KEY", "dataset": "d"
            })),
            database(serde_json::json!({
                "name": "bq_secret", "type": "bigquery", "key_json_var": "BQ_KEY_JSON", "dataset": "d"
            })),
        ];
        assert_eq!(
            first_needing_working_copy(&databases, [Some("bq_file")]),
            Some("bq_file".to_string())
        );
        assert_eq!(
            first_needing_working_copy(&databases, [Some("bq_path_var")]),
            Some("bq_path_var".to_string())
        );
        assert_eq!(
            first_needing_working_copy(&databases, [Some("bq_secret")]),
            None
        );
    }

    #[test]
    fn a_view_naming_no_database_puts_every_one_in_scope() {
        let databases = remote_and_local();
        assert_eq!(
            first_needing_working_copy(&databases, [None]),
            Some("local".to_string())
        );
        assert_eq!(
            first_needing_working_copy(&databases, [Some("pg"), None]),
            Some("local".to_string())
        );
    }

    #[test]
    fn local_duckdb_without_mirror_is_not_serve_safe() {
        let db = Database {
            name: "local".to_string(),
            database_type: DatabaseType::DuckDB(DuckDB {
                options: DuckDBOptions::Local {
                    file_search_path: ".db/".to_string(),
                },
                s3_mirror: None,
            }),
        };
        assert!(
            !database_is_serve_safe(&db),
            "a raw local DuckDB without an S3 mirror needs the working copy"
        );
    }
}
