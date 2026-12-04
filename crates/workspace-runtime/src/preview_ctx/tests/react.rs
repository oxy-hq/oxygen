//! A staff dry run's agent steps on react: the platform reads the previewed
//! org's `react_runtime` flag, hands react the held connectors it hands the
//! FSM (Postgres and ClickHouse keep their read-only path, and a write
//! through them is refused before anything is sent), and the managed
//! Airhouse's preview connector has its own: the run's verifier and overlay
//! on a credential Airhouse confirmed read-only. Memory, metrics and the
//! result archive stay off.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use agentic_connector::write_hold::connector::HELD_CODE;
use agentic_pipeline::platform::ProjectContext;
use agentic_runtime::preview_names::scoped;
use agentic_runtime::step_review::SqlReview;
use serde_json::json;

use super::super::PreviewPlatformContext;
use super::super::airhouse_writes::Step;
use super::fixture::{RUN, offline_ctx, row, seed_revision, seed_workspace};
use crate::test_airhouse::{READ_ONLY_WITHHELD, TestAirhouse};
use crate::test_support::{SKIP_MSG, test_db};
use agentic_connector::preview_airhouse::PreviewAirhousePorts;

/// One of each kind react may be handed in a dry run, on discard ports: a
/// statement that is sent fails to connect, one that is held never tries.
fn databases() -> serde_json::Value {
    json!([
        { "name": "pg", "type": "postgres", "host": "127.0.0.1", "port": "9",
          "user": "u", "password": "p", "database": "d" },
        { "name": "ch", "type": "clickhouse", "host": "http://127.0.0.1:9",
          "user": "default", "database": "default" },
        { "name": "airhouse", "type": "airhouse_managed" }
    ])
}

async fn dry_run(db: &sea_orm::DatabaseConnection) -> PreviewPlatformContext {
    dry_run_on(db, TestAirhouse::unconfigured()).await
}

async fn dry_run_on(
    db: &sea_orm::DatabaseConnection,
    airhouse: Arc<dyn PreviewAirhousePorts>,
) -> PreviewPlatformContext {
    let ws = seed_workspace(db).await;
    let staging = seed_revision(db, ws, "staging", databases()).await;
    PreviewPlatformContext::new_with(
        db,
        &row(ws, staging),
        airhouse,
        &crate::test_support::host(),
    )
    .await
    .expect("platform")
}

/// Three live orders, in the lake the stand-in Airhouse serves.
fn lake() -> Arc<Mutex<duckdb::Connection>> {
    let conn = duckdb::Connection::open_in_memory().expect("in-memory duckdb");
    conn.execute_batch(
        "CREATE SCHEMA toast_pos; CREATE TABLE toast_pos.orders (id INTEGER, amount INTEGER); \
         INSERT INTO toast_pos.orders VALUES (1, 10), (2, 20), (3, 30);",
    )
    .expect("seed the lake");
    Arc::new(Mutex::new(conn))
}

fn count(lake: &Mutex<duckdb::Connection>, table: &str) -> i64 {
    lake.lock()
        .unwrap()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// The seeded workspace has no org, so it gets what every org no override
/// names gets: react, the flag's default (this binary loads no flag cache).
/// A platform that cannot read its org reads off, as a served chat's does.
#[tokio::test]
async fn a_dry_run_reads_the_previewed_orgs_react_flag() {
    let parts = offline_ctx(HashSet::new()).await;
    assert!(
        !parts.react_runtime_enabled().await,
        "no database to read the org in: off"
    );
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    assert!(dry_run(&db).await.react_runtime_enabled().await);
}

/// What react must not do in a preview stays off whatever the org's flags
/// say: no notes read or written (and so no merge queued), no usage rows, no
/// archived results, no read-only connection built around the held ones.
#[tokio::test]
async fn react_in_a_dry_run_writes_no_memory_metrics_or_results() {
    let ctx = offline_ctx(HashSet::new()).await;
    assert!(!ctx.react_memory_enabled().await);
    assert!(ctx.metric_sink().is_none());
    assert!(ctx.result_archive().is_none());
    assert!(ctx.metric_tree_runner().is_none());
    assert!(ctx.anomaly_store().is_none());
    assert!(ctx.read_only_connector("pg").await.is_none());
}

/// Postgres and ClickHouse reach react held, with their read-only path
/// intact; a write through the read-only query react sends is refused as
/// held, before anything is sent. The managed Airhouse's preview connector
/// has a read-only path of its own (the next test shows what it reads).
#[tokio::test]
async fn react_gets_held_read_only_connectors_and_the_preview_airhouse_has_one() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ctx = dry_run(&db).await;
    for name in ["pg", "ch"] {
        let conn = ctx
            .resolve_pre_built_connector(&scoped(RUN, name))
            .await
            .unwrap_or_else(|| panic!("{name}: a held connector"));
        assert!(conn.supports_read_only(), "{name}: a read-only path");
        for write in [
            "DELETE FROM orders WHERE 1 = 1",
            "CREATE TABLE t AS SELECT 1",
        ] {
            match conn.execute_query_read_only(write, 10).await {
                Err(agentic_connector::ConnectorError::QueryFailed(d)) => {
                    assert_eq!(d.code.as_deref(), Some(HELD_CODE), "{name}: {}", d.message)
                }
                Err(e) => panic!("{name}: `{write}` must be held, got {e}"),
                Ok(_) => panic!("{name}: `{write}` must be held, and it ran"),
            }
        }
        assert!(
            conn.begin_transaction().await.is_err(),
            "{name}: no transaction"
        );
    }
    let airhouse = ctx
        .resolve_pre_built_connector("airhouse")
        .await
        .expect("the preview's Airhouse connector");
    assert!(
        airhouse.supports_read_only(),
        "a read-only path: react serves the agent"
    );
}

/// An agent step after a write step, through the connector the platform
/// hands react: it reads the step's copy, not the live table, and a write it
/// sends is refused before anything is sent, even to the copy the run
/// recorded.
#[tokio::test]
async fn a_react_step_after_a_write_step_reads_the_steps_copy() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let lake = lake();
    let ports = TestAirhouse::new(Arc::clone(&lake)).unwrap().shared();
    let ctx = dry_run_on(&db, ports).await;
    let conn = ctx
        .resolve_pre_built_connector("airhouse")
        .await
        .expect("the preview's Airhouse connector");

    // The write step, reviewed and sent as the procedure host sends it.
    let review = ctx
        .airhouse
        .as_ref()
        .expect("the preview's Airhouse side")
        .review("INSERT INTO toast_pos.orders VALUES (4, 40)", true)
        .await
        .expect("reviewed");
    let sql = match review {
        Step::Review(SqlReview::Rewrite { sql, .. }) => sql,
        other => panic!("not a rewrite: {other:?}"),
    };
    conn.execute_query(&sql, 1).await.expect("the step lands");
    let copy = "\"preview_feat_x_abc123__toast_pos\".orders";
    assert_eq!(count(&lake, copy), 4);

    // React's preflight and its read.
    assert!(conn.supports_read_only());
    conn.read_only_ready().await.expect("read-only ready");
    let read = conn
        .execute_query_read_only("SELECT * FROM toast_pos.orders", 10)
        .await
        .expect("a read");
    assert_eq!(read.result.rows.len(), 4, "the step's copy, not live's 3");

    for write in [
        format!("INSERT INTO {copy} VALUES (5, 50)"),
        "DELETE FROM toast_pos.orders".to_string(),
    ] {
        let err = conn
            .execute_query_read_only(&write, 10)
            .await
            .expect_err(&format!("`{write}` ran"));
        assert!(err.to_string().contains("Nothing was sent"), "{err}");
    }
    assert_eq!(count(&lake, copy), 4, "the copy is untouched");
    assert_eq!(count(&lake, "toast_pos.orders"), 3, "live is untouched");
}

/// An Airhouse that withholds the `read_only` claim: the platform's connector
/// still says it has the path, and its readiness, react's preflight, refuses
/// with the broker's reason, so the agent step runs on the FSM
/// (`read_only_not_ready`).
#[tokio::test]
async fn a_withheld_read_only_claim_fails_react_readiness_in_a_dry_run() {
    let Some(db) = test_db().await else {
        eprintln!("{SKIP_MSG}");
        return;
    };
    let ports = TestAirhouse::new(lake())
        .unwrap()
        .withholding_read_only()
        .shared();
    let conn = dry_run_on(&db, ports)
        .await
        .resolve_pre_built_connector("airhouse")
        .await
        .expect("the preview's Airhouse connector");
    assert!(conn.supports_read_only());
    let err = conn.read_only_ready().await.expect_err("claim withheld");
    assert!(err.to_string().contains(READ_ONLY_WITHHELD), "{err}");
}
