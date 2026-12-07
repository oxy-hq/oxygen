//! A rollup rebuild against a real DuckDB warehouse leaves no table behind,
//! and a table two builds share outlives the first to finish.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use agentic_connector::{ConnectorProvider, DatabaseConnector, DuckDbConnector};
use agentic_core::result::CellValue;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::built_table::{BuiltTable, built_table_name, is_in_flight};
use crate::rebuild::{RebuildContext, RebuildOutcome, build_layer_engine, rebuild_rollup};

pub(crate) const SCHEMA: &str = "preagg";

pub(crate) fn orders_view() -> oxy_airlayer_compat::View {
    serde_yaml::from_str(
        r#"
name: orders
table: orders
pre_aggregations:
  - name: by_status
    dimensions: [status]
    measures: [order_count]
entities:
  - name: order
    type: primary
    key: order_id
dimensions:
  - name: order_id
    type: string
    expr: order_id
  - name: status
    type: string
    expr: status
measures:
  - name: order_count
    type: count
    expr: order_id
"#,
    )
    .expect("orders view fixture parses")
}

pub(crate) fn by_status(
    view: &oxy_airlayer_compat::View,
) -> oxy_airlayer_compat::preagg::RollupSpec {
    oxy_airlayer_compat::preagg::resolve_rollups(view)
        .expect("rollups resolve")
        .remove(0)
}

pub(crate) async fn duckdb_with_orders() -> Arc<dyn DatabaseConnector> {
    let duck: Arc<dyn DatabaseConnector> =
        Arc::new(DuckDbConnector::in_memory().expect("in-memory duckdb"));
    duck.execute_statement(
        "CREATE TABLE orders AS SELECT * FROM (VALUES ('1', 'open'), ('2', 'closed'), \
         ('3', 'open')) AS t(order_id, status)",
    )
    .await
    .expect("seed orders");
    duck
}

pub(crate) async fn tables_in(connector: &Arc<dyn DatabaseConnector>, schema: &str) -> Vec<String> {
    let sql = format!(
        "SELECT table_name FROM information_schema.tables WHERE table_schema = '{schema}' \
         ORDER BY table_name"
    );
    connector
        .execute_query(&sql, 1_000)
        .await
        .expect("list tables")
        .result
        .rows
        .iter()
        .filter_map(|row| match row.0.first() {
            Some(CellValue::Text(name)) => Some(name.clone()),
            _ => None,
        })
        .collect()
}

/// Every database name resolves to the one DuckDB.
pub(crate) struct OneDatabase(pub(crate) Arc<dyn DatabaseConnector>);

#[async_trait::async_trait]
impl ConnectorProvider for OneDatabase {
    async fn get_connector(&self, _name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        Ok(Arc::clone(&self.0))
    }
}

/// Removes the workspace's cache directory under the state dir.
pub(crate) struct RemoveOnDrop(pub(crate) std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_table_name_is_the_one_airlayer_builds() {
    let view = orders_view();
    let rollup = by_status(&view);
    let entry = oxy_airlayer_compat::preagg::build_manifest_entry(
        &view,
        &rollup,
        SCHEMA,
        "20260825T000000",
    )
    .expect("manifest entry");
    assert_eq!(
        entry.table_name,
        format!(
            "{SCHEMA}.{}",
            built_table_name(&view.name, &rollup.hash, "20260825T000000")
        )
    );
}

/// The leak this fixes: each rebuild used to leave its dated table in the
/// warehouse. After a rebuild, the schema holds only `__manifest`, and the
/// rollup is still published.
#[tokio::test]
async fn a_rebuild_leaves_no_rollup_table_in_the_warehouse() {
    let duck = duckdb_with_orders().await;
    let view = orders_view();
    let rollup = by_status(&view);
    let workspace_id = Uuid::new_v4();
    let cache_dir = oxy_shared::state_dir::get_airlayer_cache_dir(workspace_id);
    let _cleanup = RemoveOnDrop(cache_dir.clone());
    let rebuild_ctx = RebuildContext {
        schema: SCHEMA.to_string(),
        workspace_id,
        database_name: "wh-rebuild-test".to_string(),
        manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        engine: build_layer_engine(vec![view.clone()], &oxy_airlayer_compat::Dialect::DuckDB)
            .expect("the layer validates"),
        builder_generation: 1,
        cancel: CancellationToken::new(),
        pull_timeout: Duration::from_secs(120),
        permits: Arc::new(tokio::sync::Semaphore::new(2)),
        blob: Arc::new(crate::blob::NoBucket),
        parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
    };
    let cache = Arc::new(RwLock::new(RefreshKeyCache::new()));

    for date_str in ["20260101T000000", "20260101T001000"] {
        let outcome = rebuild_rollup(
            view.clone(),
            rollup.clone(),
            None,
            date_str.to_string(),
            Arc::new(OneDatabase(Arc::clone(&duck))),
            rebuild_ctx.clone(),
            Arc::clone(&cache),
        )
        .await;
        match outcome {
            RebuildOutcome::Done(Ok(true)) => {}
            RebuildOutcome::Done(Ok(false)) => panic!("the rollup has rows"),
            RebuildOutcome::Done(Err(e)) => panic!("rebuild failed: {e}"),
            RebuildOutcome::CancelledBeforePublish => panic!("nothing cancelled it"),
        }
        assert_eq!(
            tables_in(&duck, SCHEMA).await,
            vec!["__manifest".to_string()],
            "the build of {date_str} left its table behind"
        );
    }
    assert!(
        cache_dir
            .join(format!("orders__{}.parquet", rollup.hash))
            .exists(),
        "the rollup was not published"
    );
}

/// Two builds can name one table (twin rollups of a view, or two cycles in
/// one second). The first to finish leaves it for the other to pull.
#[tokio::test]
async fn a_table_two_builds_share_is_dropped_by_the_last_to_finish() {
    let duck = duckdb_with_orders().await;
    let database = "wh-twin-test";
    let table = "orders__a1b2c3d4__20260101T000000";
    duck.execute_statement(&format!("CREATE SCHEMA {SCHEMA}"))
        .await
        .expect("schema");
    duck.execute_statement(&format!(
        "CREATE TABLE \"{SCHEMA}\".\"{table}\" AS SELECT 1 AS n"
    ))
    .await
    .expect("table");

    let workspace_id = Uuid::new_v4();
    let first = BuiltTable::enter(workspace_id, database, SCHEMA, table);
    let second = BuiltTable::enter(workspace_id, database, SCHEMA, table);
    first.finish(Some(&duck)).await;
    assert_eq!(tables_in(&duck, SCHEMA).await, vec![table.to_string()]);
    assert!(is_in_flight(database, SCHEMA, table));

    second.finish(Some(&duck)).await;
    assert_eq!(tables_in(&duck, SCHEMA).await, Vec::<String>::new());
    assert!(!is_in_flight(database, SCHEMA, table));
}

/// A build that is aborted before it sent anything releases its claim, and
/// there is no table to remember.
#[test]
fn an_aborted_build_releases_its_claim() {
    let (database, table) = ("wh-abort-test", "orders__a1b2c3d4__20260101T000000");
    let workspace_id = Uuid::new_v4();
    let claim = BuiltTable::enter(workspace_id, database, SCHEMA, table);
    assert!(is_in_flight(database, SCHEMA, table));
    drop(claim);
    assert!(!is_in_flight(database, SCHEMA, table));
    assert_eq!(crate::failed_drops::remembered(workspace_id), Vec::new());
}
