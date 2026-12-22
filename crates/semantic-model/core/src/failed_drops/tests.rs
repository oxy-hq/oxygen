use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use agentic_core::connector::{
    ConnectorError, ConnectorProvider, DatabaseConnector, ExecutionResult, SqlDialect,
};
use agentic_core::result::TypedRowStream;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::*;
use crate::built_table::{BuiltTable, built_table_name};
use crate::cycle::{CycleWorkspace, RollupTarget};
use crate::rebuild::{RebuildContext, RebuildOutcome, build_layer_engine, rebuild_rollup};
use crate::warehouse_table_tests::{
    OneDatabase, RemoveOnDrop, SCHEMA, by_status, duckdb_with_orders, orders_view, tables_in,
};

// ── The list ───────────────────────────────────────────────────────────────

fn failed(workspace_id: Uuid, table: &str) -> FailedDrop {
    FailedDrop {
        workspace_id,
        database: "wh".to_string(),
        schema: SCHEMA.to_string(),
        table: table.to_string(),
        attempts: 0,
    }
}

#[test]
fn a_table_is_remembered_once() {
    let workspace_id = Uuid::new_v4();
    let mut list = FailedDrops::default();
    assert_eq!(list.remember(failed(workspace_id, "a")), None);
    assert_eq!(list.remember(failed(workspace_id, "a")), None);
    assert_eq!(list.remember(failed(Uuid::new_v4(), "a")), None);
    assert_eq!(
        list.of_workspace(workspace_id),
        vec![failed(workspace_id, "a")]
    );
}

#[test]
fn a_full_list_forgets_its_oldest_table() {
    let workspace_id = Uuid::new_v4();
    let mut list = FailedDrops::default();
    for i in 0..MAX_REMEMBERED {
        assert_eq!(list.remember(failed(workspace_id, &format!("t{i}"))), None);
    }
    assert_eq!(
        list.remember(failed(workspace_id, "one more")),
        Some(failed(workspace_id, "t0"))
    );
    let tables = list.of_workspace(workspace_id);
    assert_eq!(tables.len(), MAX_REMEMBERED);
    assert_eq!(tables.first(), Some(&failed(workspace_id, "t1")));
    assert_eq!(tables.last(), Some(&failed(workspace_id, "one more")));
}

#[test]
fn a_table_whose_retries_keep_failing_is_forgotten() {
    let workspace_id = Uuid::new_v4();
    let table = failed(workspace_id, "a");
    let mut list = FailedDrops::default();
    list.remember(table.clone());
    for attempt in 1..MAX_ATTEMPTS {
        assert!(!list.retry_failed(&table), "gave up at attempt {attempt}");
        assert_eq!(list.of_workspace(workspace_id)[0].attempts, attempt);
    }
    assert!(list.retry_failed(&table));
    assert_eq!(list.of_workspace(workspace_id), Vec::new());
}

// ── Against a real DuckDB ──────────────────────────────────────────────────

/// What the wrapped warehouse refuses.
#[derive(Clone, Copy)]
enum Refuses {
    Nothing,
    /// Every statement.
    Statements,
    /// Statements that hold this text.
    StatementsWith(&'static str),
    /// Every statement once a build has pulled its table: the warehouse ended
    /// in the middle of the cycle.
    StatementsAfterThePull,
}

/// A DuckDB whose statements can be made to fail the way a closed connection
/// fails them. Queries always run.
struct Flaky {
    inner: Arc<dyn DatabaseConnector>,
    refuses: Mutex<Refuses>,
    pulled: AtomicBool,
    /// Every statement asked for, refused or not.
    statements: Mutex<Vec<String>>,
}

impl Flaky {
    fn over(inner: &Arc<dyn DatabaseConnector>, refuses: Refuses) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::clone(inner),
            refuses: Mutex::new(refuses),
            pulled: AtomicBool::new(false),
            statements: Mutex::new(Vec::new()),
        })
    }

    fn now_refuses(&self, refuses: Refuses) {
        *self.refuses.lock().unwrap() = refuses;
    }

    fn statements(&self) -> Vec<String> {
        self.statements.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for Flaky {
    fn dialect(&self) -> SqlDialect {
        self.inner.dialect()
    }

    async fn execute_query(
        &self,
        sql: &str,
        sample_limit: u64,
    ) -> Result<ExecutionResult, ConnectorError> {
        if sql.starts_with("SELECT * FROM") {
            self.pulled.store(true, Ordering::SeqCst);
        }
        self.inner.execute_query(sql, sample_limit).await
    }

    async fn execute_query_full_untyped(
        &self,
        sql: &str,
    ) -> Result<TypedRowStream, ConnectorError> {
        self.inner.execute_query_full_untyped(sql).await
    }

    async fn execute_statement(&self, sql: &str) -> Result<(), ConnectorError> {
        self.statements.lock().unwrap().push(sql.to_string());
        let refuses = *self.refuses.lock().unwrap();
        let refused = match refuses {
            Refuses::Nothing => false,
            Refuses::Statements => true,
            Refuses::StatementsWith(text) => sql.contains(text),
            Refuses::StatementsAfterThePull => self.pulled.load(Ordering::SeqCst),
        };
        if refused {
            return Err(ConnectorError::ConnectionError(
                "connection closed".to_string(),
            ));
        }
        self.inner.execute_statement(sql).await
    }
}

/// A workspace with no views, whose databases are configured or not.
struct Workspace {
    configured: bool,
}

#[async_trait::async_trait]
impl CycleWorkspace for Workspace {
    fn is_database_configured(&self, _name: &str) -> bool {
        self.configured
    }

    fn is_airhouse_database(&self, _name: &str) -> bool {
        false
    }

    async fn load_views(
        &self,
        _database_override: Option<&str>,
    ) -> Result<Vec<(oxy_airlayer_compat::View, String)>, String> {
        Ok(Vec::new())
    }
}

fn host(connector: &Arc<Flaky>, configured: bool) -> CycleHost {
    let connector: Arc<dyn DatabaseConnector> = Arc::clone(connector) as _;
    CycleHost {
        ctx: Arc::new(OneDatabase(connector)),
        views: Arc::new(Workspace { configured }),
    }
}

fn worker_config(workspace_id: Uuid) -> PreaggWorkerConfig {
    PreaggWorkerConfig {
        renewal_threshold: Duration::from_secs(60),
        workspace_id,
        schema: SCHEMA.to_string(),
        database: None,
        manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        blob: Arc::new(crate::blob::NoBucket),
        parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
        leftover_sweep: false,
        ducklake_catalog: "lake".to_string(),
    }
}

fn untargeted(workspace_id: Uuid) -> PreaggCycleRequest {
    PreaggCycleRequest {
        workspace_id,
        force: false,
        target: None,
    }
}

/// One untargeted cycle's retry for `workspace_id`.
async fn next_cycle(connector: &Arc<Flaky>, workspace_id: Uuid) {
    retry_workspace(
        &host(connector, true),
        &worker_config(workspace_id),
        &untargeted(workspace_id),
        &CancellationToken::new(),
    )
    .await;
}

async fn schema_with_table(duck: &Arc<dyn DatabaseConnector>, table: &str) {
    duck.execute_statement(&format!("CREATE SCHEMA IF NOT EXISTS {SCHEMA}"))
        .await
        .expect("schema");
    duck.execute_statement(&format!(
        "CREATE TABLE \"{SCHEMA}\".\"{table}\" AS SELECT 1 AS n"
    ))
    .await
    .expect("table");
}

fn remembered_names(workspace_id: Uuid) -> Vec<String> {
    remembered(workspace_id)
        .into_iter()
        .map(|table| table.table)
        .collect()
}

/// The staging case in small: the warehouse is away when the build drops its
/// table, and back for the workspace's next cycle.
#[tokio::test]
async fn a_drop_that_failed_is_retried_by_the_next_cycle() {
    let duck = duckdb_with_orders().await;
    let (database, table) = ("wh-retry-test", "orders__a1b2c3d4__20260101T000000");
    schema_with_table(&duck, table).await;
    let flaky = Flaky::over(&duck, Refuses::Statements);
    let connector: Arc<dyn DatabaseConnector> = Arc::clone(&flaky) as _;
    let workspace_id = Uuid::new_v4();

    BuiltTable::enter(workspace_id, database, SCHEMA, table)
        .finish(Some(&connector))
        .await;
    assert_eq!(tables_in(&duck, SCHEMA).await, vec![table.to_string()]);
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);

    flaky.now_refuses(Refuses::Nothing);
    next_cycle(&flaky, workspace_id).await;
    assert_eq!(tables_in(&duck, SCHEMA).await, Vec::<String>::new());
    assert_eq!(remembered(workspace_id), Vec::new());
}

/// Another workspace's cycle leaves the table alone: the same database name
/// can be a different warehouse there.
#[tokio::test]
async fn another_workspaces_cycle_does_not_retry_it() {
    let duck = duckdb_with_orders().await;
    let table = "orders__a1b2c3d4__20260101T000000";
    let flaky = Flaky::over(&duck, Refuses::Nothing);
    let workspace_id = Uuid::new_v4();
    remember(workspace_id, "wh-other-workspace-test", SCHEMA, table);

    next_cycle(&flaky, Uuid::new_v4()).await;

    assert_eq!(flaky.statements(), Vec::<String>::new());
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);
}

fn rebuild_ctx(
    view: &oxy_airlayer_compat::View,
    workspace_id: Uuid,
    database: &str,
) -> RebuildContext {
    RebuildContext {
        schema: SCHEMA.to_string(),
        workspace_id,
        database_name: database.to_string(),
        manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
        engine: build_layer_engine(vec![view.clone()], &oxy_airlayer_compat::Dialect::DuckDB)
            .expect("the layer validates"),
        builder_generation: 1,
        cancel: CancellationToken::new(),
        pull_timeout: Duration::from_secs(120),
        permits: Arc::new(tokio::sync::Semaphore::new(2)),
        blob: Arc::new(crate::blob::NoBucket),
        parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
    }
}

/// One rebuild of the orders rollup through `flaky`, stamped `date_str`.
async fn rebuild(
    flaky: &Arc<Flaky>,
    workspace_id: Uuid,
    database: &str,
    date_str: &str,
) -> RebuildOutcome {
    let view = orders_view();
    let rollup = by_status(&view);
    let connector: Arc<dyn DatabaseConnector> = Arc::clone(flaky) as _;
    let provider: Arc<dyn ConnectorProvider> = Arc::new(OneDatabase(connector));
    rebuild_rollup(
        view.clone(),
        rollup,
        None,
        date_str.to_string(),
        provider,
        rebuild_ctx(&view, workspace_id, database),
        Arc::new(RwLock::new(RefreshKeyCache::new())),
    )
    .await
}

/// A whole rebuild whose warehouse ends after the pull: the rollup is
/// published, its table stays, and the next cycle drops it.
#[tokio::test]
async fn a_rebuild_whose_drop_failed_leaves_no_table_after_the_next_cycle() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::StatementsAfterThePull);
    let workspace_id = Uuid::new_v4();
    let _cleanup = RemoveOnDrop(oxy_shared::state_dir::get_airlayer_cache_dir(workspace_id));
    let date_str = "20260101T000000";
    let view = orders_view();
    let table = built_table_name(&view.name, &by_status(&view).hash, date_str);

    let outcome = rebuild(&flaky, workspace_id, "wh-rebuild-drop-failed", date_str).await;
    assert!(
        matches!(outcome, RebuildOutcome::Done(Ok(true))),
        "the rollup was not published"
    );
    assert_eq!(
        tables_in(&duck, SCHEMA).await,
        vec!["__manifest".to_string(), table.clone()]
    );
    assert_eq!(remembered_names(workspace_id), vec![table]);

    flaky.now_refuses(Refuses::Nothing);
    next_cycle(&flaky, workspace_id).await;
    assert_eq!(
        tables_in(&duck, SCHEMA).await,
        vec!["__manifest".to_string()]
    );
    assert_eq!(remembered(workspace_id), Vec::new());
}

/// A build whose CTAS ran and whose manifest write then failed never reaches
/// its drop. Its table is remembered all the same.
#[tokio::test]
async fn a_build_that_failed_after_its_ctas_is_dropped_by_the_next_cycle() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::StatementsWith("INSERT INTO"));
    let workspace_id = Uuid::new_v4();
    let _cleanup = RemoveOnDrop(oxy_shared::state_dir::get_airlayer_cache_dir(workspace_id));
    let date_str = "20260101T000000";
    let view = orders_view();
    let table = built_table_name(&view.name, &by_status(&view).hash, date_str);

    let outcome = rebuild(&flaky, workspace_id, "wh-rebuild-ctas-then-fail", date_str).await;
    assert!(
        matches!(outcome, RebuildOutcome::Done(Err(_))),
        "the manifest write was refused, so the rebuild fails"
    );
    assert_eq!(
        tables_in(&duck, SCHEMA).await,
        vec!["__manifest".to_string(), table.clone()]
    );
    assert_eq!(remembered_names(workspace_id), vec![table]);

    flaky.now_refuses(Refuses::Nothing);
    next_cycle(&flaky, workspace_id).await;
    assert_eq!(
        tables_in(&duck, SCHEMA).await,
        vec!["__manifest".to_string()]
    );
    assert_eq!(remembered(workspace_id), Vec::new());
}

/// Two builds share a name, the one that sent the statements finishes first
/// and leaves the table to the other, and the other stops before it sends
/// anything. The table exists, so it is remembered.
#[tokio::test]
async fn a_shared_table_is_remembered_when_its_last_build_stops_early() {
    let duck = duckdb_with_orders().await;
    let (database, table) = ("wh-twin-stop-test", "orders__a1b2c3d4__20260101T000000");
    schema_with_table(&duck, table).await;
    let workspace_id = Uuid::new_v4();

    let first = BuiltTable::enter(workspace_id, database, SCHEMA, table);
    let second = BuiltTable::enter(workspace_id, database, SCHEMA, table);
    first.mark_statements_sent();
    first.finish(Some(&duck)).await;
    assert_eq!(remembered(workspace_id), Vec::new());

    drop(second);
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);
}

/// A warehouse that is still away costs one statement a cycle, and a table
/// whose drop keeps failing is given up on.
#[tokio::test]
async fn a_warehouse_still_away_gets_one_statement_a_cycle() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::Statements);
    let workspace_id = Uuid::new_v4();
    let tables = ["orders__a1__20260101T000000", "orders__a2__20260101T000000"];
    for table in tables {
        remember(workspace_id, "wh-still-away-test", SCHEMA, table);
    }

    next_cycle(&flaky, workspace_id).await;
    assert_eq!(flaky.statements().len(), 1);
    let waiting = remembered(workspace_id);
    assert_eq!(
        waiting.iter().map(|t| t.attempts).collect::<Vec<_>>(),
        vec![1, 0]
    );

    for _ in 1..MAX_ATTEMPTS {
        next_cycle(&flaky, workspace_id).await;
    }
    assert_eq!(flaky.statements().len(), MAX_ATTEMPTS as usize);
    assert_eq!(remembered_names(workspace_id), vec![tables[1].to_string()]);
}

/// A person's Rebuild of one rollup is not kept waiting for the retry.
#[tokio::test]
async fn a_targeted_cycle_does_not_retry() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::Nothing);
    let workspace_id = Uuid::new_v4();
    let table = "orders__a1b2c3d4__20260101T000000";
    remember(workspace_id, "wh-targeted-test", SCHEMA, table);

    let request = PreaggCycleRequest {
        workspace_id,
        force: true,
        target: Some(RollupTarget {
            view: "orders".to_string(),
            rollup: "by_status".to_string(),
        }),
    };
    retry_workspace(
        &host(&flaky, true),
        &worker_config(workspace_id),
        &request,
        &CancellationToken::new(),
    )
    .await;

    assert_eq!(flaky.statements(), Vec::<String>::new());
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);
}

/// A cancelled cycle starts no drop, and the table waits for the next one.
#[tokio::test]
async fn a_cancelled_cycle_starts_no_drop() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::Nothing);
    let workspace_id = Uuid::new_v4();
    let table = "orders__a1b2c3d4__20260101T000000";
    remember(workspace_id, "wh-cancelled-test", SCHEMA, table);
    let cancel = CancellationToken::new();
    cancel.cancel();

    retry_workspace(
        &host(&flaky, true),
        &worker_config(workspace_id),
        &untargeted(workspace_id),
        &cancel,
    )
    .await;

    assert_eq!(flaky.statements(), Vec::<String>::new());
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);
}

/// A build of the same name that is running now drops the table itself.
#[tokio::test]
async fn a_table_a_running_build_holds_is_left_to_that_build() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::Nothing);
    let workspace_id = Uuid::new_v4();
    let (database, table) = ("wh-held-test", "orders__a1b2c3d4__20260101T000000");
    remember(workspace_id, database, SCHEMA, table);
    let running = BuiltTable::enter(workspace_id, database, SCHEMA, table);

    next_cycle(&flaky, workspace_id).await;

    assert_eq!(flaky.statements(), Vec::<String>::new());
    assert_eq!(remembered_names(workspace_id), vec![table.to_string()]);
    drop(running);
}

/// A database the workspace no longer has cannot be reached, so its tables
/// are forgotten without a statement.
#[tokio::test]
async fn a_table_on_a_database_the_workspace_dropped_is_forgotten() {
    let duck = duckdb_with_orders().await;
    let flaky = Flaky::over(&duck, Refuses::Nothing);
    let workspace_id = Uuid::new_v4();
    remember(
        workspace_id,
        "wh-unconfigured-test",
        SCHEMA,
        "orders__a1b2c3d4__20260101T000000",
    );

    retry_workspace(
        &host(&flaky, false),
        &worker_config(workspace_id),
        &untargeted(workspace_id),
        &CancellationToken::new(),
    )
    .await;

    assert_eq!(flaky.statements(), Vec::<String>::new());
    assert_eq!(remembered(workspace_id), Vec::new());
}
