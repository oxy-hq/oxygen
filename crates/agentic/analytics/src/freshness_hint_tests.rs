//! The hint's cache serves a stale line at once while one refresh runs, and a
//! cold miss waits no longer than its budget. Every test runs on a paused
//! clock, so an `await` that waited shows up as virtual time passing.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentic_core::connector::{ConnectorError, DatabaseConnector, ExecutionResult, SqlDialect};
use agentic_core::result::{CellValue, QueryRow};
use tokio::time::Instant;

use super::{
    COLD_BUDGET, HINT_LAST_RESORT, HINT_MAX_AGE, HINT_TTL, compute_freshness_hint, quote_relation,
};

/// Answers `MAX(watermark)` with its current date after its current delay,
/// counting the probes it is sent.
struct Dated {
    through: Mutex<&'static str>,
    delay: Mutex<Duration>,
    probes: AtomicUsize,
}

impl Dated {
    fn new(through: &'static str, delay: Duration) -> Arc<Self> {
        Arc::new(Self {
            through: Mutex::new(through),
            delay: Mutex::new(delay),
            probes: AtomicUsize::new(0),
        })
    }

    fn set(&self, through: &'static str, delay: Duration) {
        *self.through.lock().unwrap() = through;
        *self.delay.lock().unwrap() = delay;
    }

    fn probes(&self) -> usize {
        self.probes.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl DatabaseConnector for Dated {
    fn dialect(&self) -> SqlDialect {
        SqlDialect::DuckDb
    }

    async fn execute_query(&self, _: &str, _: u64) -> Result<ExecutionResult, ConnectorError> {
        self.probes.fetch_add(1, Ordering::SeqCst);
        let delay = *self.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        let through = *self.through.lock().unwrap();
        let mut result = ExecutionResult::empty();
        result.result.rows = vec![QueryRow(vec![CellValue::Text(through.into())])];
        result.result.total_row_count = 1;
        Ok(result)
    }
}

const ORDERS: &str = r#"
name: orders
description: Orders
table: shop.orders
datasource: wh
meta:
  freshness_watermark_column: ["loaded_at"]
dimensions:
  - name: id
    type: string
    expr: id
"#;

fn catalog() -> crate::SemanticCatalog {
    let view = crate::airlayer_compat::parse_view_yaml(ORDERS).unwrap();
    let layer = oxy_airlayer_compat::SemanticLayer::new(vec![view], None);
    let dialects = oxy_airlayer_compat::DatasourceDialectMap::with_default(
        oxy_airlayer_compat::Dialect::DuckDB,
    );
    let engine = oxy_airlayer_compat::SemanticEngine::from_semantic_layer(layer, dialects).unwrap();
    crate::SemanticCatalog::from_engine(engine)
}

fn wh(db: &Arc<Dated>) -> HashMap<String, Arc<dyn DatabaseConnector>> {
    HashMap::from([("wh".to_string(), db.clone() as Arc<dyn DatabaseConnector>)])
}

/// The hint for `key`, and how much virtual time computing it took.
async fn hint(key: &str, db: &Arc<Dated>) -> (Option<String>, Duration) {
    let started = Instant::now();
    let hint = compute_freshness_hint(key, &catalog(), &wh(db), "wh").await;
    (hint, started.elapsed())
}

fn line(through: &str) -> Option<String> {
    Some(format!("Data coverage: orders through {through}."))
}

/// Past the TTL the cached line is served at once, with no wait on the
/// warehouse; one refresh runs however many runs ask meanwhile, and its
/// answer is served once it lands.
#[tokio::test(start_paused = true)]
async fn a_stale_hint_is_served_at_once_while_one_refresh_runs() {
    let db = Dated::new("2026-01-01", Duration::ZERO);
    let key = "freshness-hint-tests-stale";
    assert_eq!(hint(key, &db).await, (line("2026-01-01"), Duration::ZERO));

    tokio::time::advance(HINT_TTL + Duration::from_secs(1)).await;
    db.set("2026-01-02", Duration::from_secs(5));
    assert_eq!(hint(key, &db).await, (line("2026-01-01"), Duration::ZERO));
    assert_eq!(hint(key, &db).await, (line("2026-01-01"), Duration::ZERO));
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert_eq!(db.probes(), 2, "one refresh for both stale reads");

    assert_eq!(hint(key, &db).await, (line("2026-01-02"), Duration::ZERO));
    assert_eq!(db.probes(), 2, "the refreshed line is fresh again");
}

/// A cold miss waits for the probe only up to the budget, then the run goes
/// on without the line; the probe still lands, and the next run is served
/// from the cache at once.
#[tokio::test(start_paused = true)]
async fn a_cold_miss_waits_no_longer_than_its_budget() {
    let db = Dated::new("2026-02-01", Duration::from_secs(10));
    let key = "freshness-hint-tests-cold";
    let (cold, waited) = hint(key, &db).await;
    assert_eq!(cold, None);
    assert_about(waited, COLD_BUDGET);

    tokio::time::sleep(Duration::from_secs(10)).await;
    assert_eq!(hint(key, &db).await, (line("2026-02-01"), Duration::ZERO));
    assert_eq!(db.probes(), 1);
}

/// A line older than the max age is not served: the run waits for the probe
/// as on a cold miss, and gets the new line when it lands in time.
#[tokio::test(start_paused = true)]
async fn a_hint_past_its_max_age_is_not_served() {
    let db = Dated::new("2026-03-01", Duration::ZERO);
    let key = "freshness-hint-tests-expired";
    assert_eq!(hint(key, &db).await.0, line("2026-03-01"));

    tokio::time::advance(HINT_MAX_AGE).await;
    db.set("2026-03-02", Duration::from_millis(200));
    let (refreshed, waited) = hint(key, &db).await;
    assert_eq!(refreshed, line("2026-03-02"));
    assert_about(waited, Duration::from_millis(200));
}

/// Runs further apart than the max age, on a warehouse slower than the
/// budget: each run waits the budget and then gets the line the run before it
/// probed, not none. Past the last resort the old line is dropped.
#[tokio::test(start_paused = true)]
async fn a_slow_probe_past_the_max_age_falls_back_to_the_last_line() {
    let db = Dated::new("2026-04-01", Duration::ZERO);
    let key = "freshness-hint-tests-last-resort";
    assert_eq!(hint(key, &db).await.0, line("2026-04-01"));

    tokio::time::advance(HINT_MAX_AGE + Duration::from_secs(1)).await;
    db.set("2026-04-02", Duration::from_secs(10));
    let (served, waited) = hint(key, &db).await;
    assert_eq!(served, line("2026-04-01"));
    assert_about(waited, COLD_BUDGET);

    tokio::time::sleep(Duration::from_secs(10)).await;
    tokio::time::advance(HINT_MAX_AGE + Duration::from_secs(1)).await;
    db.set("2026-04-03", Duration::from_secs(10));
    assert_eq!(hint(key, &db).await.0, line("2026-04-02"));

    tokio::time::sleep(Duration::from_secs(10)).await;
    tokio::time::advance(HINT_LAST_RESORT).await;
    let (expired, waited) = hint(key, &db).await;
    assert_eq!(expired, None);
    assert_about(waited, COLD_BUDGET);
}

/// `waited` is `expected`, give or take the timer's millisecond tick.
fn assert_about(waited: Duration, expected: Duration) {
    let tick = Duration::from_millis(2);
    assert!(
        waited >= expected && waited <= expected + tick,
        "waited {waited:?}, expected {expected:?}"
    );
}

#[test]
fn a_relation_is_quoted_part_by_part_unless_the_author_quoted_it() {
    assert_eq!(quote_relation("orders"), "\"orders\"");
    assert_eq!(quote_relation("db.sch.t"), "\"db\".\"sch\".\"t\"");
    assert_eq!(quote_relation("my\"t.x"), "\"my\"\"t.x\"");
}
