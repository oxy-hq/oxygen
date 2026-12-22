//! `run_preagg_task` end to end, against a real in-memory DuckDB: the events
//! it emits, the outcome it answers with, and what it leaves on disk. These
//! pin every branch of the cycle, so the cycle can be reshaped without
//! changing what a run page or a status poll sees.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use agentic_connector::{ConnectorProvider, DatabaseConnector, DuckDbConnector};
use agentic_core::delegation::TaskOutcome;
use oxy_airlayer_compat::query::refresh_key_cache::RefreshKeyCache;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use super::{CycleHost, CycleWorkspace, PreaggCycleRequest, RollupTarget, run_preagg_task};
use crate::generation::{PREAGG_BUILDER_GENERATION, read_builder_generation};
use crate::warehouse_table_tests::RemoveOnDrop;
use crate::worker_config::PreaggWorkerConfig;

type Event = (String, serde_json::Value);

/// `orders` with a one-hour `every` refresh key, or none.
fn orders(name: &str, refresh_key: Option<&str>) -> oxy_airlayer_compat::View {
    let key = match refresh_key {
        Some(rk) => format!("refresh_key:\n  {rk}\n"),
        None => String::new(),
    };
    serde_yaml::from_str(&format!(
        r#"
name: {name}
table: orders
{key}pre_aggregations:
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
"#
    ))
    .expect("orders view fixture parses")
}

const EVERY_HOUR: &str = "every: \"1h\"";

struct Views {
    views: Vec<(oxy_airlayer_compat::View, String)>,
    configured: bool,
    load_error: Option<String>,
}

#[async_trait::async_trait]
impl CycleWorkspace for Views {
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
        match &self.load_error {
            Some(e) => Err(e.clone()),
            None => Ok(self.views.clone()),
        }
    }
}

/// The one warehouse, or a refusal naming the database.
struct Provider(Option<Arc<dyn DatabaseConnector>>);

#[async_trait::async_trait]
impl ConnectorProvider for Provider {
    async fn get_connector(&self, name: &str) -> Result<Arc<dyn DatabaseConnector>, String> {
        self.0
            .clone()
            .ok_or_else(|| format!("{name} refused the connection"))
    }
}

async fn duckdb(rows: &str) -> Arc<dyn DatabaseConnector> {
    let duck: Arc<dyn DatabaseConnector> =
        Arc::new(DuckDbConnector::in_memory().expect("in-memory duckdb"));
    duck.execute_statement(&format!(
        "CREATE TABLE orders AS SELECT * FROM (VALUES {rows}) AS t(order_id, status)"
    ))
    .await
    .expect("seed orders");
    duck
}

async fn orders_duckdb() -> Arc<dyn DatabaseConnector> {
    duckdb("('1', 'open'), ('2', 'closed'), ('3', 'open')").await
}

/// One workspace across several cycles: the cache dir and the refresh-key
/// cache live as long as it does.
struct Workspace {
    id: Uuid,
    cache: Arc<RwLock<RefreshKeyCache>>,
    _cleanup: RemoveOnDrop,
}

impl Workspace {
    fn new() -> Self {
        let id = Uuid::new_v4();
        Self {
            id,
            cache: Arc::new(RwLock::new(RefreshKeyCache::new())),
            _cleanup: RemoveOnDrop(oxy_shared::state_dir::get_airlayer_cache_dir(id)),
        }
    }

    fn cache_dir(&self) -> std::path::PathBuf {
        oxy_shared::state_dir::get_airlayer_cache_dir(self.id)
    }

    fn request(&self, force: bool, target: Option<(&str, &str)>) -> PreaggCycleRequest {
        PreaggCycleRequest {
            workspace_id: self.id,
            force,
            target: target.map(|(view, rollup)| RollupTarget {
                view: view.to_string(),
                rollup: rollup.to_string(),
            }),
        }
    }

    async fn cycle(
        &self,
        views: Views,
        provider: Provider,
        request: PreaggCycleRequest,
        cancel: CancellationToken,
    ) -> (Vec<Event>, Vec<TaskOutcome>) {
        let config = PreaggWorkerConfig {
            renewal_threshold: Duration::from_secs(60),
            workspace_id: self.id,
            schema: "preagg".to_string(),
            database: None,
            manifest_write_lock: Arc::new(tokio::sync::Mutex::new(())),
            blob: Arc::new(crate::blob::NoBucket),
            parquet: Arc::new(crate::warehouse::DuckDbParquetForTests),
            leftover_sweep: false,
            ducklake_catalog: "lake".to_string(),
        };
        let (event_tx, mut event_rx) = mpsc::channel(256);
        let (outcome_tx, mut outcome_rx) = mpsc::channel(8);
        run_preagg_task(
            Arc::new(config),
            Arc::clone(&self.cache),
            CycleHost {
                ctx: Arc::new(provider),
                views: Arc::new(views),
            },
            request,
            event_tx,
            outcome_tx,
            cancel,
        )
        .await;
        let mut events = Vec::new();
        while let Ok(event) = event_rx.try_recv() {
            events.push(event);
        }
        let mut outcomes = Vec::new();
        while let Ok(outcome) = outcome_rx.try_recv() {
            outcomes.push(outcome);
        }
        (events, outcomes)
    }

    /// An untargeted, unforced cycle over `views` on the DuckDB.
    async fn plain(
        &self,
        views: Vec<oxy_airlayer_compat::View>,
        duck: &Arc<dyn DatabaseConnector>,
    ) -> (Vec<Event>, Vec<TaskOutcome>) {
        self.cycle(
            loaded(views),
            Provider(Some(Arc::clone(duck))),
            self.request(false, None),
            CancellationToken::new(),
        )
        .await
    }
}

fn loaded(views: Vec<oxy_airlayer_compat::View>) -> Views {
    Views {
        views: views.into_iter().map(|v| (v, "wh".to_string())).collect(),
        configured: true,
        load_error: None,
    }
}

fn names(events: &[Event]) -> Vec<&str> {
    events.iter().map(|(name, _)| name.as_str()).collect()
}

fn done(outcomes: &[TaskOutcome]) -> &str {
    match outcomes {
        [TaskOutcome::Done { answer, .. }] => answer,
        other => panic!("expected one Done, got {} outcomes", other.len()),
    }
}

fn failed(outcomes: &[TaskOutcome]) -> &str {
    match outcomes {
        [TaskOutcome::Failed(message)] => message,
        other => panic!("expected one Failed, got {} outcomes", other.len()),
    }
}

// ── Before any rollup is looked at ────────────────────────────────────────

#[tokio::test]
async fn a_view_load_failure_fails_the_cycle_with_no_events() {
    let ws = Workspace::new();
    let views = Views {
        views: Vec::new(),
        configured: true,
        load_error: Some("scan source gone".to_string()),
    };
    let (events, outcomes) = ws
        .cycle(
            views,
            Provider(None),
            ws.request(false, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(failed(&outcomes), "load_view_files: scan source gone");
    assert!(events.is_empty());
    assert_eq!(read_builder_generation(&ws.cache_dir()), None);
}

#[tokio::test]
async fn a_rollup_that_will_not_resolve_fails_the_cycle_before_anything_runs() {
    let ws = Workspace::new();
    let mut view = orders("orders", Some(EVERY_HOUR));
    view.pre_aggregations.as_mut().unwrap()[0]
        .measures
        .push("total_orderz".to_string());
    let duck = orders_duckdb().await;
    let (events, outcomes) = ws.plain(vec![view], &duck).await;
    let message = failed(&outcomes);
    assert!(message.starts_with("preagg: "), "{message}");
    assert!(message.contains("total_orderz"), "{message}");
    assert!(events.is_empty());
    assert_eq!(read_builder_generation(&ws.cache_dir()), None);
}

// ── The skip gates ────────────────────────────────────────────────────────

#[tokio::test]
async fn an_unconfigured_database_skips_its_rollups_and_still_stamps_the_generation() {
    let ws = Workspace::new();
    let mut views = loaded(vec![orders("orders", Some(EVERY_HOUR))]);
    views.configured = false;
    let (events, outcomes) = ws
        .cycle(
            views,
            Provider(None),
            ws.request(false, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(names(&events), vec!["preagg_rollup_skipped_no_datasource"]);
    assert_eq!(
        events[0].1,
        serde_json::json!({"view": "orders", "rollup": "by_status", "database": "wh"})
    );
    assert_eq!(
        done(&outcomes),
        "all rollups are up to date (1 skipped: 1 datasource not configured)"
    );
    assert_eq!(
        read_builder_generation(&ws.cache_dir()),
        Some(PREAGG_BUILDER_GENERATION)
    );
}

#[tokio::test]
async fn a_rollup_with_no_refresh_key_is_skipped_unless_forced() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let (events, outcomes) = ws.plain(vec![orders("orders", None)], &duck).await;
    assert_eq!(names(&events), vec!["preagg_rollup_skipped_no_refresh_key"]);
    assert_eq!(
        done(&outcomes),
        "all rollups are up to date (1 skipped: 1 no refresh_key)"
    );
}

#[tokio::test]
async fn a_forced_cycle_builds_a_rollup_that_has_no_refresh_key() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let (events, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", None)]),
            Provider(Some(Arc::clone(&duck))),
            ws.request(true, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        names(&events),
        vec!["preagg_rollup_started", "preagg_rollup_done"]
    );
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
    assert!(
        ws.cache_dir().join("manifest.json").exists(),
        "the rollup was not published"
    );
}

#[tokio::test]
async fn a_targeted_cycle_touches_only_its_rollup() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let views = vec![
        orders("orders", Some(EVERY_HOUR)),
        orders("returns", Some(EVERY_HOUR)),
    ];
    let (events, outcomes) = ws
        .cycle(
            loaded(views),
            Provider(Some(duck)),
            ws.request(false, Some(("returns", "by_status"))),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        names(&events),
        vec!["preagg_rollup_started", "preagg_rollup_done"]
    );
    assert_eq!(events[0].1["view"], "returns");
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
}

#[tokio::test]
async fn a_target_no_view_declares_covers_nothing() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let (events, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", Some(EVERY_HOUR))]),
            Provider(Some(duck)),
            ws.request(true, Some(("orders", "no_such_rollup"))),
            CancellationToken::new(),
        )
        .await;
    assert!(events.is_empty());
    assert_eq!(done(&outcomes), "all rollups are up to date");
    // A targeted cycle that covered nothing still stamps: nothing is built.
    assert_eq!(
        read_builder_generation(&ws.cache_dir()),
        Some(PREAGG_BUILDER_GENERATION)
    );
}

// ── Freshness ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_rollup_built_within_its_interval_is_fresh_on_the_next_cycle() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let view = || vec![orders("orders", Some(EVERY_HOUR))];

    let (events, outcomes) = ws.plain(view(), &duck).await;
    assert_eq!(
        names(&events),
        vec!["preagg_rollup_started", "preagg_rollup_done"]
    );
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");

    let (events, outcomes) = ws.plain(view(), &duck).await;
    assert_eq!(names(&events), vec!["preagg_rollup_fresh"]);
    assert_eq!(done(&outcomes), "all rollups are up to date");
}

#[tokio::test]
async fn a_failed_probe_is_reported_and_stops_the_heartbeat_but_not_a_forced_cycle() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let probe = || {
        vec![orders(
            "orders",
            Some("sql: \"SELECT nope FROM no_such_table\""),
        )]
    };

    let (events, outcomes) = ws.plain(probe(), &duck).await;
    assert_eq!(names(&events), vec!["preagg_refresh_key_error"]);
    assert_eq!(done(&outcomes), "all rollups are up to date");

    let (events, outcomes) = ws
        .cycle(
            loaded(probe()),
            Provider(Some(duck)),
            ws.request(true, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(
        names(&events),
        vec![
            "preagg_refresh_key_error",
            "preagg_rollup_started",
            "preagg_rollup_done"
        ]
    );
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
}

// ── The fan-out and its outcome ───────────────────────────────────────────

#[tokio::test]
async fn an_unreachable_database_fails_its_rollups_without_starting_them() {
    let ws = Workspace::new();
    let (events, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", None)]),
            Provider(None),
            ws.request(true, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(names(&events), vec!["preagg_rollup_failed"]);
    assert_eq!(
        events[0].1["error"],
        "get_connector(wh) failed: wh refused the connection"
    );
    assert_eq!(failed(&outcomes), "1 of 1 rollups failed");
}

#[tokio::test]
async fn a_layer_that_does_not_validate_is_one_failure_and_nothing_is_started() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    // Two views of one name resolve one by one and refuse together.
    let views = vec![
        orders("orders", Some(EVERY_HOUR)),
        orders("orders", Some(EVERY_HOUR)),
    ];
    let (events, outcomes) = ws.plain(views, &duck).await;
    let message = failed(&outcomes);
    assert!(
        message.starts_with(
            "preagg: the semantic model does not validate, so no rollup can be planned (DuckDB): "
        ),
        "{message}"
    );
    assert!(events.is_empty());
    assert_eq!(read_builder_generation(&ws.cache_dir()), None);
}

#[tokio::test]
async fn a_rollup_that_rebuilds_to_zero_rows_is_retracted_not_counted_as_rebuilt() {
    let ws = Workspace::new();
    let duck = duckdb("('1', 'open')").await;
    duck.execute_statement("DELETE FROM orders")
        .await
        .expect("empty the table");
    let (events, outcomes) = ws
        .plain(vec![orders("orders", Some(EVERY_HOUR))], &duck)
        .await;
    assert_eq!(
        names(&events),
        vec!["preagg_rollup_started", "preagg_rollup_retracted"]
    );
    assert_eq!(
        done(&outcomes),
        "rebuilt 0 of 1 rollups, 1 retracted as empty"
    );
}

#[tokio::test]
async fn a_cancelled_cycle_starts_nothing_and_counts_nothing() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let cancel = CancellationToken::new();
    cancel.cancel();
    let (events, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", Some(EVERY_HOUR))]),
            Provider(Some(duck)),
            ws.request(true, None),
            cancel,
        )
        .await;
    assert!(events.is_empty());
    assert_eq!(done(&outcomes), "rebuilt 0 of 1 rollups");
}

// ── The builder generation ────────────────────────────────────────────────

#[tokio::test]
async fn a_built_rollup_from_an_older_generation_is_rebuilt_without_a_key_or_force() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    // Build once, forced: the manifest now lists the rollup and the stamp is
    // current (the first cycle found no built rollup to owe).
    let (_, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", None)]),
            Provider(Some(Arc::clone(&duck))),
            ws.request(true, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
    // An older builder built it: stale stamp, and no ledger record at the
    // current generation.
    std::fs::write(ws.cache_dir().join("builder_generation"), "0").expect("stamp");
    std::fs::remove_file(ws.cache_dir().join("rollup_ledger.json")).expect("ledger");

    let (events, outcomes) = ws.plain(vec![orders("orders", None)], &duck).await;
    assert_eq!(
        names(&events),
        vec!["preagg_rollup_started", "preagg_rollup_done"]
    );
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
    assert_eq!(
        read_builder_generation(&ws.cache_dir()),
        Some(PREAGG_BUILDER_GENERATION)
    );
}

#[tokio::test]
async fn a_cancelled_sweep_leaves_the_stamp_unwritten() {
    let ws = Workspace::new();
    let duck = orders_duckdb().await;
    let (_, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", None)]),
            Provider(Some(Arc::clone(&duck))),
            ws.request(true, None),
            CancellationToken::new(),
        )
        .await;
    assert_eq!(done(&outcomes), "rebuilt 1 of 1 rollups");
    std::fs::write(ws.cache_dir().join("builder_generation"), "0").expect("stamp");
    std::fs::remove_file(ws.cache_dir().join("rollup_ledger.json")).expect("ledger");

    let cancel = CancellationToken::new();
    cancel.cancel();
    let (events, outcomes) = ws
        .cycle(
            loaded(vec![orders("orders", None)]),
            Provider(Some(duck)),
            ws.request(false, None),
            cancel,
        )
        .await;
    assert!(events.is_empty());
    assert_eq!(done(&outcomes), "rebuilt 0 of 1 rollups");
    assert_eq!(read_builder_generation(&ws.cache_dir()), Some(0));
}
