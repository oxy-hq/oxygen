//! The Postgres connector reads its schema on the first `prepare_schema`, not
//! when it connects, and never answers an empty schema in place of a failed
//! read.
//!
//! Run with:
//!
//!   cargo nextest run -p agentic-connector --features postgres \
//!     --test integration -E 'test(postgres_schema_tests)'

#![cfg(feature = "postgres")]

use std::time::{SystemTime, UNIX_EPOCH};

use agentic_connector::{DatabaseConnector, PostgresConnector};
use tokio_postgres::{Client, NoTls};

use crate::postgres_tests::{Dsn, test_dsn};

/// A name no other test (or earlier run) uses.
fn unique(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is past 1970")
        .as_nanos();
    format!("{prefix}_{}_{nanos}", std::process::id())
}

/// A superuser session on `database`.
async fn superuser(dsn: &Dsn, database: &str) -> Client {
    let (client, connection) = tokio_postgres::Config::new()
        .host(&dsn.host)
        .port(dsn.port)
        .user(&dsn.user)
        .password(&dsn.password)
        .dbname(database)
        .connect(NoTls)
        .await
        .expect("the admin connects");
    tokio::spawn(connection);
    client
}

/// A login role that cannot read `information_schema` in its own database,
/// so the connector's schema read fails there while any other query works.
/// Dropped by [`Unreadable::cleanup`].
struct Unreadable {
    dsn: Dsn,
    admin: Client,
    name: String,
}

impl Unreadable {
    async fn new() -> Option<Self> {
        let dsn = test_dsn().await?;
        let admin = superuser(&dsn, &dsn.database).await;
        // Not `pg_…`: Postgres reserves role names with that prefix.
        let name = unique("lazy_pg");
        for stmt in [
            format!("CREATE DATABASE {name}"),
            format!("CREATE ROLE {name} LOGIN PASSWORD 'lazy'"),
        ] {
            admin.simple_query(&stmt).await.expect(&stmt);
        }
        // Schema privileges are per database: this touches only the new one.
        superuser(&dsn, &name)
            .await
            .simple_query("REVOKE USAGE ON SCHEMA information_schema FROM PUBLIC")
            .await
            .expect("revoke information_schema");
        Some(Self { dsn, admin, name })
    }

    fn connector(&self) -> PostgresConnector {
        PostgresConnector::new(
            &self.dsn.host,
            self.dsn.port,
            &self.name,
            "lazy",
            &self.name,
        )
    }

    async fn cleanup(self) {
        let name = &self.name;
        for stmt in [
            format!("DROP DATABASE {name} WITH (FORCE)"),
            format!("DROP ROLE {name}"),
        ] {
            self.admin.simple_query(&stmt).await.expect(&stmt);
        }
    }
}

/// A plain query connects without reading the schema: it works where the
/// read would fail, and afterwards the schema is still "not prepared" rather
/// than the read's failure (or, as before, an empty schema).
#[tokio::test]
async fn a_plain_query_works_when_the_schema_read_would_fail() {
    let Some(db) = Unreadable::new().await else {
        eprintln!("skipping: no Postgres");
        return;
    };
    let conn = db.connector();
    conn.execute_query_full("SELECT 1")
        .await
        .expect("a plain query needs no schema");
    let err = conn
        .introspect_schema()
        .expect_err("nothing read yet is an error, not an empty schema");
    assert!(err.to_string().contains("schema not prepared"), "{err}");
    drop(conn);
    db.cleanup().await;
}

/// Whoever needs the schema gets the read's failure, never an empty schema in
/// its place: "no tables" would tell an agent the warehouse is empty. A
/// failure is not kept as the answer: the next prepare reads again (and fails
/// again, here).
#[tokio::test]
async fn a_schema_consumer_gets_the_read_failure() {
    let Some(db) = Unreadable::new().await else {
        eprintln!("skipping: no Postgres");
        return;
    };
    let conn = db.connector();

    // Never connected: an error, not the empty schema it used to answer.
    let before = conn
        .introspect_schema()
        .expect_err("nothing read yet is an error, not an empty schema");
    assert!(
        before.to_string().contains("schema not prepared"),
        "{before}"
    );

    for attempt in 1..=2 {
        let err = conn
            .prepare_schema()
            .await
            .expect_err("the schema read fails for this role");
        assert!(
            err.to_string().contains("permission denied"),
            "attempt {attempt}: {err}"
        );
        let got = conn
            .introspect_schema()
            .expect_err("a failed read is reported, not an empty schema");
        assert!(
            got.to_string().contains("permission denied"),
            "attempt {attempt}: {got}"
        );
    }
    drop(conn);
    db.cleanup().await;
}

/// Where the read works, the first `prepare_schema` reads it and every later
/// `introspect_schema` answers from that read; a second prepare does not read
/// again.
#[tokio::test]
async fn prepare_reads_the_schema_once() {
    let Some(dsn) = test_dsn().await else {
        eprintln!("skipping: no Postgres");
        return;
    };
    let admin = superuser(&dsn, &dsn.database).await;
    let first = unique("first_pg");
    let later = unique("later_pg");
    admin
        .simple_query(&format!("CREATE TABLE {first} (id int, customer_id int)"))
        .await
        .expect("create first");
    let conn = PostgresConnector::new(&dsn.host, dsn.port, &dsn.user, &dsn.password, &dsn.database);

    conn.prepare_schema().await.expect("the schema reads");
    let info = conn.introspect_schema().expect("prepared");
    let table = info
        .tables
        .iter()
        .find(|t| t.name == first)
        .unwrap_or_else(|| panic!("{first} is listed"));
    let columns: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(columns, ["id", "customer_id"]);

    admin
        .simple_query(&format!("CREATE TABLE {later} (id int)"))
        .await
        .expect("create later");
    conn.prepare_schema().await.expect("already read");
    let again = conn.introspect_schema().expect("prepared");
    assert!(
        !again.tables.iter().any(|t| t.name == later),
        "a second prepare read the schema again"
    );

    drop(conn);
    admin
        .simple_query(&format!("DROP TABLE {first}; DROP TABLE {later}"))
        .await
        .expect("drop tables");
}
