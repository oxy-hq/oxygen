use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use agentic_connector::{
    ConnectorError, DatabaseConnector, DuckDbConnector, ExecutionResult, SqlDialect,
};
use async_trait::async_trait;
use chrono::NaiveDateTime;

use super::*;

fn stamp(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%S").expect("a stamp")
}

/// Everything older than 2026-06-01 may go.
fn cutoff() -> NaiveDateTime {
    stamp("20260601T000000")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn none_in_flight(_: &str) -> bool {
    false
}

fn select(tables: &[&str], views: &[&str], protected: &[&str]) -> Vec<String> {
    let protected: HashSet<String> = protected.iter().map(|s| s.to_string()).collect();
    select_leftovers(&names(tables), views, &protected, cutoff(), &none_in_flight)
}

#[test]
fn an_old_table_of_a_declared_view_is_a_leftover() {
    assert_eq!(
        select(&["orders__a1b2c3d4__20260101T120000"], &["orders"], &[]),
        names(&["orders__a1b2c3d4__20260101T120000"])
    );
}

#[test]
fn a_name_not_shaped_like_a_build_is_never_selected() {
    let tables = [
        "__manifest",
        "orders",
        "orders__notes",
        "orders__a1b2c3d4",
        // Legacy date-only stamp.
        "orders__a1b2c3d4__20260101",
        // Not hex.
        "orders__a1b2c3dz__20260101T120000",
        "orders__A1B2C3D4__20260101T120000",
        "orders____20260101T120000",
        // A stamp of the right length that is not a time.
        "orders__a1b2c3d4__20261341T120000",
        "orders__a1b2c3d4__20260101X120000",
        // Trailing text after the stamp.
        "orders__a1b2c3d4__20260101T120000__x",
        "orders__a1b2c3d4__20260101T120000x",
        // Prefix before the view.
        "x_orders__a1b2c3d4__20260101T120000",
    ];
    assert_eq!(select(&tables, &["orders"], &[]), Vec::<String>::new());
}

#[test]
fn a_table_the_manifest_names_is_never_selected() {
    let table = "orders__a1b2c3d4__20260101T120000";
    assert_eq!(
        select(&[table], &["orders"], &[table]),
        Vec::<String>::new()
    );
}

#[test]
fn a_table_younger_than_the_cutoff_is_never_selected() {
    let tables = [
        "orders__a1b2c3d4__20260601T000000",
        "orders__a1b2c3d4__20260601T000001",
        "orders__a1b2c3d4__20261201T000000",
    ];
    assert_eq!(select(&tables, &["orders"], &[]), Vec::<String>::new());
}

#[test]
fn another_views_table_is_never_selected() {
    let tables = [
        "refunds__a1b2c3d4__20260101T120000",
        "orders_items__a1b2c3d4__20260101T120000",
        "orders__b__a1b2c3d4__20260101T120000",
    ];
    assert_eq!(select(&tables, &["orders"], &[]), Vec::<String>::new());
}

#[test]
fn a_view_whose_name_holds_the_separator_matches_only_its_own_tables() {
    // `a__b`'s table must not read as a table of `a` with hash `b`.
    let tables = ["a__b__a1b2c3d4__20260101T120000"];
    assert_eq!(select(&tables, &["a"], &[]), Vec::<String>::new());
    assert_eq!(select(&tables, &["a", "a__b"], &[]), names(&tables));
}

#[test]
fn a_table_a_build_in_this_process_holds_is_never_selected() {
    let table = "orders__a1b2c3d4__20260101T120000";
    let held = |name: &str| name == table;
    let selected = select_leftovers(
        &names(&[table]),
        &["orders"],
        &HashSet::new(),
        cutoff(),
        &held,
    );
    assert_eq!(selected, Vec::<String>::new());
}

#[test]
fn one_sweep_drops_at_most_its_cap() {
    let tables: Vec<String> = (0..MAX_DROPS_PER_SWEEP + 10)
        .map(|i| format!("orders__{i:08x}__20260101T120000"))
        .collect();
    let refs: Vec<&str> = tables.iter().map(String::as_str).collect();
    assert_eq!(select(&refs, &["orders"], &[]).len(), MAX_DROPS_PER_SWEEP);
}

// ── Against a real DuckDB ──────────────────────────────────────────────────

const SCHEMA: &str = "AIRLAYER";

fn orders_view() -> oxy_airlayer_compat::View {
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

/// The stand-in for the DuckLake metadata catalog of `lake`: its two tables,
/// as views over DuckDB's own. Not named after `current_database()`
/// (`memory`), as over Airhouse's wire.
const METADATA: &[&str] = &[
    "ATTACH ':memory:' AS \"__ducklake_metadata_lake\"",
    "CREATE VIEW \"__ducklake_metadata_lake\".ducklake_schema AS \
     SELECT oid AS schema_id, schema_name, CAST(NULL AS BIGINT) AS end_snapshot \
     FROM duckdb_schemas() WHERE database_name = 'memory'",
    "CREATE VIEW \"__ducklake_metadata_lake\".ducklake_table AS \
     SELECT schema_oid AS schema_id, table_name, CAST(NULL AS BIGINT) AS end_snapshot \
     FROM duckdb_tables() WHERE database_name = 'memory'",
];

/// DuckDB with the one method only the Airhouse connector has, run as that
/// connector runs it, and the batches it was asked for.
struct Batching {
    duck: DuckDbConnector,
    batches: Mutex<Vec<Vec<String>>>,
    fail_drops: bool,
}

#[async_trait]
impl DatabaseConnector for Batching {
    fn dialect(&self) -> SqlDialect {
        self.duck.dialect()
    }

    async fn execute_query(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        self.duck.execute_query(sql, sample_limit).await
    }

    async fn execute_statement(&self, sql: &str) -> Result<(), ConnectorError> {
        self.duck.execute_statement(sql).await
    }

    async fn drop_tables_in_one_transaction(
        &self,
        schema: &str,
        tables: &[String],
    ) -> Result<(), ConnectorError> {
        self.batches.lock().unwrap().push(tables.to_vec());
        if self.fail_drops {
            return Err(ConnectorError::Other("the batch failed".into()));
        }
        for table in tables {
            let sql = format!("DROP TABLE IF EXISTS \"{schema}\".\"{table}\"");
            self.duck.execute_statement(&sql).await?;
        }
        Ok(())
    }
}

fn batching(fail_drops: bool) -> Arc<Batching> {
    Arc::new(Batching {
        duck: DuckDbConnector::in_memory().expect("in-memory duckdb"),
        batches: Mutex::default(),
        fail_drops,
    })
}

async fn with_orders(duck: Arc<dyn DatabaseConnector>) -> Arc<dyn DatabaseConnector> {
    for sql in METADATA {
        duck.execute_statement(sql).await.expect(sql);
    }
    duck.execute_statement(
        "CREATE TABLE orders AS SELECT * FROM (VALUES ('1', 'open'), ('2', 'closed')) \
         AS t(order_id, status)",
    )
    .await
    .expect("seed orders");
    duck
}

async fn duckdb_with_orders() -> Arc<dyn DatabaseConnector> {
    with_orders(batching(false)).await
}

async fn tables_in(connector: &Arc<dyn DatabaseConnector>, schema: &str) -> Vec<String> {
    let sql = format!(
        "SELECT table_name FROM information_schema.tables WHERE table_catalog = 'memory' \
         AND table_schema = '{schema}' ORDER BY table_name"
    );
    first_column(connector, &sql, 10_000)
        .await
        .expect("list tables")
}

async fn create_empty(connector: &Arc<dyn DatabaseConnector>, schema: &str, table: &str) {
    connector
        .execute_statement(&format!(
            "CREATE TABLE \"{schema}\".\"{table}\" AS SELECT 1 AS n"
        ))
        .await
        .unwrap_or_else(|e| panic!("create {schema}.{table}: {e}"));
}

/// A real build plan (schema, `__manifest`, the rollup table and its manifest
/// row), then the leftovers the sweep must tell apart.
#[tokio::test]
async fn the_sweep_drops_only_old_leftovers_of_declared_views() {
    let duck = duckdb_with_orders().await;
    let view = orders_view();
    let rollup = oxy_airlayer_compat::preagg::resolve_rollups(&view)
        .expect("rollups resolve")
        .remove(0);
    // Built long ago, but the manifest still names it.
    let plan = oxy_airlayer_compat::preagg::collect_build_sql(
        &[&view],
        SCHEMA,
        "20200101T000000",
        &oxy_airlayer_compat::Dialect::DuckDB,
        None,
        None,
    )
    .expect("plan");
    crate::warehouse::execute_build_plan(&duck, &plan)
        .await
        .expect("build");
    let current = format!("orders__{}__20200101T000000", rollup.hash);

    let leftover = "orders__deadbeef__20200102T000000";
    let young = format!(
        "orders__deadbeef__{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S")
    );
    let other_view = "refunds__deadbeef__20200102T000000";
    let legacy = "orders__deadbeef__20200102";
    let unrelated = "orders__notes";
    for table in [leftover, young.as_str(), other_view, legacy, unrelated] {
        create_empty(&duck, SCHEMA, table).await;
    }
    duck.execute_statement("CREATE SCHEMA other")
        .await
        .expect("other schema");
    create_empty(&duck, "other", leftover).await;

    let dropped = sweep_database(
        &duck,
        &SweepScope {
            catalog: "lake",
            schema: SCHEMA,
            database: "wh-sweep-test",
            workspace_id: Uuid::nil(),
            views: &["orders"],
            cancel: &CancellationToken::new(),
        },
    )
    .await;

    assert_eq!(dropped, 1);
    let mut expected = vec![
        "__manifest".to_string(),
        current,
        legacy.to_string(),
        unrelated.to_string(),
        young,
        other_view.to_string(),
    ];
    expected.sort();
    assert_eq!(tables_in(&duck, SCHEMA).await, expected);
    assert_eq!(tables_in(&duck, "other").await, names(&[leftover]));
}

/// No `__manifest` means the protected set is unknown, so nothing goes.
#[tokio::test]
async fn without_a_readable_manifest_the_sweep_drops_nothing() {
    let duck = duckdb_with_orders().await;
    duck.execute_statement(&format!("CREATE SCHEMA \"{SCHEMA}\""))
        .await
        .expect("schema");
    let leftover = "orders__deadbeef__20200102T000000";
    create_empty(&duck, SCHEMA, leftover).await;

    let dropped = sweep_database(
        &duck,
        &SweepScope {
            catalog: "lake",
            schema: SCHEMA,
            database: "wh-sweep-test-no-manifest",
            workspace_id: Uuid::nil(),
            views: &["orders"],
            cancel: &CancellationToken::new(),
        },
    )
    .await;

    assert_eq!(dropped, 0);
    assert_eq!(tables_in(&duck, SCHEMA).await, names(&[leftover]));
}

/// A cancelled cycle starts no drop.
#[tokio::test]
async fn a_cancelled_sweep_drops_nothing() {
    let duck = duckdb_with_orders().await;
    let view = orders_view();
    let plan = oxy_airlayer_compat::preagg::collect_build_sql(
        &[&view],
        SCHEMA,
        "20200101T000000",
        &oxy_airlayer_compat::Dialect::DuckDB,
        None,
        None,
    )
    .expect("plan");
    crate::warehouse::execute_build_plan(&duck, &plan)
        .await
        .expect("build");
    let leftover = "orders__deadbeef__20200102T000000";
    create_empty(&duck, SCHEMA, leftover).await;
    let cancel = CancellationToken::new();
    cancel.cancel();

    let dropped = sweep_database(
        &duck,
        &SweepScope {
            catalog: "lake",
            schema: SCHEMA,
            database: "wh-sweep-test-cancelled",
            workspace_id: Uuid::nil(),
            views: &["orders"],
            cancel: &cancel,
        },
    )
    .await;

    assert_eq!(dropped, 0);
    assert!(
        tables_in(&duck, SCHEMA)
            .await
            .contains(&leftover.to_string())
    );
}

fn worker_config(leftover_sweep: bool) -> PreaggWorkerConfig {
    PreaggWorkerConfig {
        renewal_threshold: Duration::from_secs(60),
        workspace_id: Uuid::nil(),
        schema: SCHEMA.to_string(),
        database: None,
        manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        blob: Arc::new(crate::blob::NoBucket),
        parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
        leftover_sweep,
        ducklake_catalog: "lake".to_string(),
    }
}

fn cycle_request(target: Option<crate::cycle::RollupTarget>) -> PreaggCycleRequest {
    PreaggCycleRequest {
        workspace_id: Uuid::nil(),
        force: false,
        target,
    }
}

/// The sweep is off unless the deployment opts in: an untargeted cycle on a
/// deployment that did not set `OXY_PREAGG_LEFTOVER_SWEEP` does not sweep.
#[test]
fn the_sweep_does_not_run_unless_the_deployment_opts_in() {
    assert!(!sweep_enabled(&worker_config(false), &cycle_request(None)));
    assert!(sweep_enabled(&worker_config(true), &cycle_request(None)));
}

/// A targeted cycle never sweeps, opted in or not.
#[test]
fn a_targeted_cycle_never_sweeps() {
    let target = || {
        Some(crate::cycle::RollupTarget {
            view: "orders".to_string(),
            rollup: "daily".to_string(),
        })
    };
    assert!(!sweep_enabled(
        &worker_config(true),
        &cycle_request(target())
    ));
    assert!(!sweep_enabled(
        &worker_config(false),
        &cycle_request(target())
    ));
}

/// The batch is one call for all the leftovers; a failed one drops nothing and
/// nothing is kept for the one-table-at-a-time retry.
#[tokio::test]
async fn a_sweep_drops_one_batch_and_a_failed_batch_drops_nothing() {
    let leftovers = [
        "orders__deadbeef__20200102T000000",
        "orders__deadbeef__20200103T000000",
    ];
    for (fail, database) in [(false, "wh-batch-ok"), (true, "wh-batch-fails")] {
        let fake = batching(fail);
        let duck = with_orders(fake.clone()).await;
        duck.execute_statement(&format!("CREATE SCHEMA \"{SCHEMA}\""))
            .await
            .expect("schema");
        duck.execute_statement(&format!(
            "CREATE TABLE \"{SCHEMA}\".__manifest (table_name VARCHAR)"
        ))
        .await
        .expect("manifest");
        for table in leftovers {
            create_empty(&duck, SCHEMA, table).await;
        }
        let workspace_id = Uuid::new_v4();
        let cancel = CancellationToken::new();
        let protected = manifest_tables(&duck, SCHEMA).await;
        assert!(protected.is_ok(), "{protected:?}");

        let dropped = sweep_database(
            &duck,
            &SweepScope {
                catalog: "lake",
                schema: SCHEMA,
                database,
                workspace_id,
                views: &["orders"],
                cancel: &cancel,
            },
        )
        .await;

        assert_eq!(*fake.batches.lock().unwrap(), vec![names(&leftovers)]);
        assert_eq!(dropped, if fail { 0 } else { 2 });
        assert_eq!(
            tables_in(&duck, SCHEMA).await.len(),
            if fail { 3 } else { 1 }
        );
    }
}

// ── The listing ────────────────────────────────────────────────────────────

#[test]
fn the_listing_reads_one_keyset_page_of_the_metadata_catalog() {
    let literal = SqlDialect::DuckDb.string_literal();
    assert_eq!(
        listing_sql("lake", "AIR'LAYER", "o'r", 1000, literal).as_deref(),
        Some(
            "SELECT t.table_name FROM \"__ducklake_metadata_lake\".ducklake_table t \
             JOIN \"__ducklake_metadata_lake\".ducklake_schema s ON s.schema_id = t.schema_id \
             WHERE t.end_snapshot IS NULL AND s.end_snapshot IS NULL \
             AND s.schema_name = 'AIR''LAYER' AND t.table_name > 'o''r' \
             ORDER BY t.table_name LIMIT 1000"
        )
    );
}

#[test]
fn a_catalog_name_that_is_not_a_plain_identifier_is_refused() {
    let literal = SqlDialect::DuckDb.string_literal();
    for catalog in ["", "la\"ke", "a b", "lake;", "lake.main", "l'k"] {
        assert_eq!(
            listing_sql(catalog, SCHEMA, "", 1, literal),
            None,
            "{catalog:?}"
        );
    }
}

/// Against the engine: two names a page, so the keyset has to move on and
/// never repeat a name.
#[tokio::test]
async fn the_pages_of_the_listing_cover_the_schema_once_in_order() {
    let duck = duckdb_with_orders().await;
    duck.execute_statement(&format!("CREATE SCHEMA \"{SCHEMA}\""))
        .await
        .expect("schema");
    for table in ["t1", "t2", "t3", "t4", "t5"] {
        create_empty(&duck, SCHEMA, table).await;
    }
    let seen = Mutex::new(Vec::new());
    let cancel = CancellationToken::new();
    let stop = Stop {
        cancel: &cancel,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    let page = |after: String| list_page(&duck, "lake", SCHEMA, after, 2);
    let everything = |page: &[String]| {
        seen.lock().unwrap().push(page.to_vec());
        page.to_vec()
    };

    let picked = collect_candidates(page, 2, everything, &stop)
        .await
        .expect("lists");

    assert_eq!(picked, names(&["t1", "t2", "t3", "t4", "t5"]));
    assert_eq!(
        *seen.lock().unwrap(),
        vec![names(&["t1", "t2"]), names(&["t3", "t4"]), names(&["t5"])]
    );
}

/// A page source that answers `pages` in turn, records what it was asked
/// after, and runs `then` after each page.
async fn paged(
    pages: Vec<Vec<String>>,
    cancel: &CancellationToken,
    then: impl Fn(),
) -> (Vec<String>, Vec<String>) {
    let asked = Mutex::new(Vec::new());
    let mut pages = pages.into_iter();
    let stop = Stop {
        cancel,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    let page = |after: String| {
        asked.lock().unwrap().push(after);
        let next = pages.next().unwrap_or_default();
        then();
        std::future::ready(Ok(next))
    };
    let picked = collect_candidates(page, 2, <[String]>::to_vec, &stop)
        .await
        .expect("pages");
    (picked, asked.into_inner().unwrap())
}

#[tokio::test]
async fn a_short_page_ends_the_listing() {
    let pages = vec![names(&["a", "b"]), names(&["c"]), names(&["d", "e"])];
    let (picked, asked) = paged(pages, &CancellationToken::new(), || {}).await;
    assert_eq!(picked, names(&["a", "b", "c"]));
    assert_eq!(asked, names(&["", "b"]));
}

#[tokio::test]
async fn the_listing_ends_at_the_drop_cap() {
    let full: Vec<String> = (0..MAX_DROPS_PER_SWEEP + 1)
        .map(|i| format!("{i:05}"))
        .collect();
    let pages = vec![full.clone(), full];
    let (picked, asked) = paged(pages, &CancellationToken::new(), || {}).await;
    assert_eq!(picked.len(), MAX_DROPS_PER_SWEEP);
    assert_eq!(asked.len(), 1);
}

#[tokio::test]
async fn a_cancel_ends_the_listing() {
    let cancel = CancellationToken::new();
    let pages = vec![names(&["a", "b"]), names(&["c", "d"])];
    let (_, asked) = paged(pages, &cancel, || cancel.cancel()).await;
    assert_eq!(asked.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn past_the_deadline_no_page_starts_and_what_was_found_is_kept() {
    let asked = Mutex::new(0);
    let cancel = CancellationToken::new();
    let stop = Stop {
        cancel: &cancel,
        deadline: Instant::now() + Duration::from_secs(25),
    };
    let page = |_after: String| {
        let n = {
            let mut asked = asked.lock().unwrap();
            *asked += 1;
            *asked
        };
        async move {
            tokio::time::sleep(Duration::from_secs(10)).await;
            Ok(names(&[&format!("{n}a"), &format!("{n}b")]))
        }
    };
    let picked = collect_candidates(page, 2, <[String]>::to_vec, &stop)
        .await
        .expect("pages");
    assert_eq!(picked, names(&["1a", "1b", "2a", "2b", "3a", "3b"]));
}
