//! The Airhouse connector reads its schema on first use, not when it connects.
//!
//! The test Postgres stands in for Airhouse's pgwire endpoint, as in
//! `oxy-workspace-runtime`'s pool tests: the schema read is one
//! `information_schema.columns` query over the simple protocol, which Postgres
//! answers the same way. A plain query avoids `DESCRIBE` (DuckDB only) by being
//! statement-form (`SHOW`), which the connector sends as written.
//!
//! Run with:
//!
//!   cargo nextest run -p agentic-connector --features postgres,airhouse \
//!     --test integration -E 'test(airhouse_tests)'

#![cfg(all(feature = "postgres", feature = "airhouse"))]

use std::time::{SystemTime, UNIX_EPOCH};

use agentic_connector::{AirhouseConnector, DatabaseConnector};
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
/// so the Airhouse connector's schema read fails there while any other query
/// works. Dropped by [`Unreadable::cleanup`].
struct Unreadable {
    dsn: Dsn,
    admin: Client,
    name: String,
}

impl Unreadable {
    async fn new() -> Option<Self> {
        let dsn = test_dsn().await?;
        let admin = superuser(&dsn, &dsn.database).await;
        let name = unique("ah_lazy");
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

    async fn connect(&self) -> Result<AirhouseConnector, agentic_connector::ConnectorError> {
        AirhouseConnector::new(
            &self.dsn.host,
            self.dsn.port,
            &self.name,
            "lazy",
            &self.name,
        )
        .await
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

/// The staging OOM: a connection that only runs a query must not need the
/// schema. Before, `new` read it and failed with it, so a role that cannot
/// read `information_schema` could not run `SHOW` either.
#[tokio::test]
async fn a_plain_query_works_when_the_schema_read_would_fail() {
    let Some(db) = Unreadable::new().await else {
        eprintln!("skipping: no Postgres to stand in for Airhouse");
        return;
    };
    let conn = db
        .connect()
        .await
        .expect("connecting no longer reads the schema");
    let shown = conn
        .execute_query("SHOW server_version", 10)
        .await
        .expect("a plain query needs no schema");
    assert_eq!(shown.result.rows.len(), 1, "{:?}", shown.result.rows);
    drop(conn);
    db.cleanup().await;
}

/// …but whoever does need the schema still gets the failure, at the point of
/// use, and never an empty schema in its place: "no tables" would tell an
/// agent the warehouse is empty. A failure is not kept as the answer either:
/// the next prepare reads again (and fails again, here).
#[tokio::test]
async fn a_schema_consumer_still_gets_the_read_failure() {
    let Some(db) = Unreadable::new().await else {
        eprintln!("skipping: no Postgres to stand in for Airhouse");
        return;
    };
    let conn = db.connect().await.expect("connects");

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
        let msg = err.to_string();
        assert!(
            msg.contains("airhouse schema introspection failed")
                && msg.contains("permission denied"),
            "attempt {attempt}: {msg}"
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
/// `introspect_schema` answers from that read, tables qualified as
/// `"schema"."table"`.
#[tokio::test]
async fn prepare_reads_the_schema_once_and_introspect_returns_it() {
    let Some(dsn) = test_dsn().await else {
        eprintln!("skipping: no Postgres to stand in for Airhouse");
        return;
    };
    let admin = superuser(&dsn, &dsn.database).await;
    let s = unique("ah_ok");
    for stmt in [
        format!("CREATE SCHEMA {s}"),
        format!("CREATE TABLE {s}.orders (id int, customer_id int)"),
    ] {
        admin.simple_query(&stmt).await.expect(&stmt);
    }
    let conn = AirhouseConnector::new(&dsn.host, dsn.port, &dsn.user, &dsn.password, &dsn.database)
        .await
        .expect("connects");

    let before = conn
        .introspect_schema()
        .expect_err("nothing read yet is an error, not an empty schema");
    assert!(
        before.to_string().contains("schema not prepared"),
        "{before}"
    );

    conn.prepare_schema().await.expect("the schema reads");
    let qualified = format!("\"{s}\".\"orders\"");
    let info = conn.introspect_schema().expect("prepared");
    let table = info
        .tables
        .iter()
        .find(|t| t.name == qualified)
        .unwrap_or_else(|| panic!("{qualified} is listed"));
    let columns: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(columns, ["id", "customer_id"]);

    // Read once: a table created after the read is not seen by this
    // connection, and a second prepare does not read again.
    admin
        .simple_query(&format!("CREATE TABLE {s}.later (id int)"))
        .await
        .expect("create later");
    conn.prepare_schema().await.expect("already read");
    let again = conn.introspect_schema().expect("prepared");
    let later = format!("\"{s}\".\"later\"");
    assert!(
        !again.tables.iter().any(|t| t.name == later),
        "a second prepare read the schema again"
    );

    drop(conn);
    admin
        .simple_query(&format!("DROP SCHEMA {s} CASCADE"))
        .await
        .expect("drop schema");
}
