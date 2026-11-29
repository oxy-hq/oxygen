//! A staff dry run's agent steps on react: the platform reads the previewed
//! org's `react_runtime` flag, hands react the held connectors it hands the
//! FSM (Postgres and ClickHouse keep their read-only path, and a write
//! through them is refused before anything is sent), and the managed
//! Airhouse's preview connector has none, so its agents stay on the FSM.
//! Memory, metrics and the result archive stay off.

use std::collections::HashSet;

use agentic_pipeline::platform::ProjectContext;
use agentic_runtime::preview_names::scoped;
use oxy_app_core::write_hold::connector::HELD_CODE;
use serde_json::json;

use super::super::PreviewPlatformContext;
use super::fixture::{RUN, offline_ctx, row, seed_revision, seed_workspace};
use crate::test_airhouse::TestAirhouse;
use crate::test_support::{SKIP_MSG, test_db};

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
    let ws = seed_workspace(db).await;
    let staging = seed_revision(db, ws, "staging", databases()).await;
    PreviewPlatformContext::new_with(
        db,
        &row(ws, staging),
        TestAirhouse::unconfigured(),
        &crate::test_support::host(),
    )
    .await
    .expect("platform")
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
/// has no read-only path, so react's preflight keeps its agent on the FSM.
#[tokio::test]
async fn react_gets_held_read_only_connectors_and_airhouse_has_none() {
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
        !airhouse.supports_read_only(),
        "no read-only path: react falls back to the FSM"
    );
}
