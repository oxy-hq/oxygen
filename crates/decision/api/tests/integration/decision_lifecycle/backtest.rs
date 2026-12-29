//! `backtest` end to end (ruling R-b6): a past window replayed on its actual inputs as one
//! scenario, the loaders asked as of its start, the outputs reported against their actual
//! measures; with candidates, each paired against the then-live run.

use oxy_api_decision::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;
use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use chrono::{Duration, NaiveDateTime, Utc};
use oxy_api_decision::decision::inputs::{SeriesReader, SeriesReaders};
use oxy_api_decision::decision::{DecisionRunPayload, Mode};
use oxy_decision::spec::StepUnit;
use oxy_decision_wire::window::DecisionWindow;
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Map, Value, json};

use oxy_api_decision::decision::DecisionRunExecutor;
use oxy_api_decision::decision::detail::{DetailFilter, DetailSink, DetailStatus, NoDetailSink};
use oxy_api_decision::decision::entities::EntityLister;
use oxy_decision::DetailRow;
use oxy_decision::spec::EntitiesSpec;
use uuid::Uuid;

use super::fake::{FakeHost, Script};
use super::harness::{Lister, candidates, executor, payload, row, run, setup};
use super::seed::{self, World};

fn today() -> NaiveDateTime {
    Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap()
}

/// Daily demand (`sales.units`) and units sold (`sales.sold`): A 2 a day, B 3 a day, for
/// the 120 days to yesterday. The real world never ran out, so sold is demand.
struct Sales;

#[async_trait::async_trait]
impl SeriesReader for Sales {
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        let SeriesQuery {
            measure,
            time_dimension,
            entity_key: key,
            granularity: unit,
            period: (start, end),
            filter: _,
        } = q;
        assert!(
            ["sales.units", "sales.sold"].contains(&measure),
            "{measure}"
        );
        assert_eq!(
            (time_dimension, key, unit),
            ("sales.day", "sku", StepUnit::Day)
        );
        let days = |per_day: f64| {
            (1..=120)
                .map(|k| (today() - Duration::days(k), per_day))
                .filter(|(t, _)| *t >= start && *t < end)
                .collect::<Vec<_>>()
        };
        Ok([("A", days(2.0)), ("B", days(3.0))]
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(e, rows)| (e.to_string(), rows))
            .collect())
    }

    async fn attribute(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
}

pub(crate) fn readers() -> SeriesReaders {
    Arc::new(|_| Box::new(Sales))
}

/// The seeded decision with `demand` read from `sales.units` and `sold` compared with
/// `sales.sold`.
pub(crate) async fn with_backtest(db: &DatabaseConnection, w: &World) {
    with_definition(db, w, backtest_definition()).await;
}

/// The seeded decision file with its backtest: `demand` from `sales.units`, `sold` compared
/// with `sales.sold`.
pub(crate) fn backtest_definition() -> Value {
    let mut def = seed::definition();
    def["inputs"]["demand"] = json!({
        "source": "empirical",
        "measure": "sales.units",
        "time_dimension": "day",
    });
    def["backtest"] = json!({ "time_dimension": "day", "compare": { "sold": "sales.sold" } });
    def
}

/// The seeded decision, compiled as `def`.
pub(crate) async fn with_definition(db: &DatabaseConnection, w: &World, def: Value) {
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE decision_definitions SET definition = $1 WHERE revision_id = $2 AND name = $3",
        [def.into(), w.revision.into(), seed::DECISION.into()],
    ))
    .await
    .expect("give the decision a backtest");
}

/// The 4 days from 10 days ago.
pub(crate) fn window() -> DecisionWindow {
    let day = |k: i64| (today() - Duration::days(k)).date().to_string();
    DecisionWindow {
        start: day(10),
        end: day(6),
    }
}

pub(crate) fn backtest_payload(w: &World, run_id: uuid::Uuid) -> DecisionRunPayload {
    let mut p = payload(w, run_id, Mode::Backtest);
    p.window = Some(window());
    p
}

fn ship(q: i64) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("ship_qty".into(), json!(q));
    m
}

async fn backtested(
    db: &DatabaseConnection,
    script: &Arc<Script>,
    p: &DecisionRunPayload,
) -> Value {
    let x = executor(db, script).with_series_readers(readers());
    let outcome = run(&x, p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(db, p.run_id).await;
    assert_eq!(r.status, "done", "error: {:?}", r.error);
    assert_eq!(r.mode, "backtest");
    r.backtest.expect("a backtest stores its report")
}

/// Stock 5, nothing shipped: A sells 2+2+1+0 = 5 of its 8, B 3+2+0+0 = 5 of its 12. The
/// replay ran on the actual demand (the `sampler`'s would be 1 + scenario + entity), as
/// one scenario, with the loaders asked as of the window's start.
#[tokio::test(flavor = "multi_thread")]
async fn backtest_on_actuals_reports_simulated_vs_actual() {
    let (db, w) = setup().await;
    with_backtest(&db, &w).await;
    let script = Arc::new(Script::default());
    *script.initial_stock.lock().unwrap() = 5.0;
    let run_id = seed::queue(&db, &w, "backtest").await;
    let report = backtested(&db, &script, &backtest_payload(&w, run_id)).await;

    let row_of = |entity: &str| {
        (report["per_entity"].as_array().unwrap().iter())
            .find(|r| r["entity"] == entity && r["output"] == "sold")
            .cloned()
            .unwrap_or_else(|| panic!("no row for {entity}: {report}"))
    };
    assert_eq!(row_of("A")["simulated"], json!(5.0));
    assert_eq!(row_of("A")["actual"], json!(8.0));
    assert_eq!(row_of("A")["error_pct"], json!(-0.375));
    assert_eq!(row_of("B")["simulated"], json!(5.0));
    assert_eq!(row_of("B")["actual"], json!(12.0));
    assert_eq!(
        report["total"],
        json!([{ "output": "sold", "simulated": 10.0, "actual": 20.0, "error_pct": -0.5 }])
    );
    assert_eq!(report["window"]["steps"], 4);
    assert_eq!(
        report["counterfactual"],
        json!([]),
        "no candidates, no counterfactual"
    );

    let as_of = format!("{}T00:00:00Z", window().start);
    let args = script.loader_args.lock().unwrap().clone();
    let of = |export: &str| args.iter().find(|(e, _)| e == export).unwrap().1.clone();
    assert_eq!(of("currentParameters"), json!([{ "asOf": as_of }]));
    assert_eq!(of("initialState"), json!([["A", "B"], { "asOf": as_of }]));
    assert!(
        args.iter().all(|(e, _)| e != "sampler"),
        "every input is replayed on its actuals: {args:?}"
    );
    let c = candidates(&db, run_id).await;
    assert_eq!(c.len(), 1, "the then-live run only");
    let r = row(&db, run_id).await;
    assert_eq!(r.batches_planned, Some(1), "one scenario of one candidate");
    assert_eq!(r.inputs_as_of["backtest.as_of"], json!(as_of));
}

/// A sink that keeps what each run wrote.
#[derive(Default)]
struct Written(std::sync::Mutex<Vec<(Uuid, Vec<DetailRow>)>>);

#[async_trait::async_trait]
impl DetailSink for Written {
    async fn write(
        &self,
        _: Uuid,
        run_id: Uuid,
        rows: &[DetailRow],
    ) -> Result<DetailStatus, String> {
        self.0.lock().unwrap().push((run_id, rows.to_vec()));
        Ok(DetailStatus::Written { rows: rows.len() })
    }

    async fn read(&self, _: Uuid, _: Uuid, _: DetailFilter) -> Result<Vec<DetailRow>, String> {
        unreachable!("write only")
    }
}

/// A backtest that asked for detail writes its rows; one that did not writes none, and its
/// report is the same.
#[tokio::test(flavor = "multi_thread")]
async fn backtest_writes_detail_rows_only_when_asked() {
    let (db, w) = setup().await;
    with_backtest(&db, &w).await;
    let script = Arc::new(Script::default());
    *script.initial_stock.lock().unwrap() = 5.0;
    let sink = Arc::new(Written::default());
    let x = DecisionRunExecutor::new(
        db.clone(),
        Arc::new(FakeHost(script.clone())),
        sink.clone(),
        Arc::new(Lister),
        crate::no_runtime::ports(),
    )
    .with_run_queue(crate::durable_run_queue::run_queue_arc())
    .with_series_readers(readers());
    let mut ended = vec![];
    for asked in [false, true] {
        let run_id = seed::queue(&db, &w, "backtest").await;
        let mut p = backtest_payload(&w, run_id);
        p.keep_detail = asked;
        let outcome = run(&x, &p).await;
        assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
        ended.push(row(&db, run_id).await);
    }
    let [plain, asked] = &ended[..] else {
        panic!("two runs")
    };
    assert!(plain.backtest.is_some());
    assert_eq!(plain.backtest, asked.backtest);
    assert_eq!(plain.detail_status, None);

    let written = sink.0.lock().unwrap();
    let [(run_id, rows)] = &written[..] else {
        panic!("one run writes detail, not {}", written.len())
    };
    assert_eq!(*run_id, asked.run_id);
    let status = format!("written: {} rows", rows.len());
    assert_eq!(asked.detail_status, Some(status));
    // A sells 2 + 2 + 1 + 0 of its stock of 5 (one scenario: every quantile is the value).
    let sold: Vec<f64> = (rows.iter())
        .filter(|r| r.entity == "A" && r.field == "outputs.sold")
        .map(|r| r.quantiles["p50"].unwrap())
        .collect();
    assert_eq!(sold, [2.0, 2.0, 1.0, 0.0]);
}

/// `ship_qty: 8` against the then-live 0, on the same actuals: it sells all 20 against
/// 10, and its candidate row is paired against the then-live run with one pair per
/// metric — the difference, and no interval from a single draw. With `parameters`, the
/// then-live run is the request's, not `currentParameters`'.
#[tokio::test(flavor = "multi_thread")]
async fn counterfactual_pairs_against_then_live() {
    let (db, w) = setup().await;
    with_backtest(&db, &w).await;
    let script = Arc::new(Script::default());
    *script.initial_stock.lock().unwrap() = 5.0;
    let run_id = seed::queue(&db, &w, "backtest").await;
    let mut p = backtest_payload(&w, run_id);
    p.candidates = vec![ship(8)];
    let report = backtested(&db, &script, &p).await;
    assert_eq!(
        report["counterfactual"],
        json!([{ "candidate": 1, "scored": true, "total": [
            { "output": "sold", "simulated": 20.0, "then_live": 10.0, "diff": 10.0 }
        ] }])
    );
    let stored = oxy_api_decision::decision::store::list_candidates(&db, run_id)
        .await
        .unwrap();
    assert_eq!(stored[0].parameters, json!({ "ship_qty": 0 }), "then-live");
    assert_eq!(
        (stored[1].ordinal, stored[1].role.as_str()),
        (1, "evaluated")
    );
    assert_eq!(stored[1].scenarios_scored, 1);
    let lost = &stored[1].vs_baseline.as_ref().unwrap()[0];
    assert_eq!(lost["metric"], "lost");
    assert_eq!(lost["n_pairs"], 1);
    assert_eq!(lost["mean_diff"], json!(-10.0), "unmet 3 + 7 → 0");
    assert_eq!(lost["inference"], json!({ "withheld": "SinglePair" }));

    let run_id = seed::queue(&db, &w, "backtest").await;
    let mut p = backtest_payload(&w, run_id);
    p.parameters = Some(ship(8));
    let report = backtested(&db, &script, &p).await;
    assert_eq!(report["total"][0]["simulated"], json!(20.0));
    let stored = oxy_api_decision::decision::store::list_candidates(&db, run_id)
        .await
        .unwrap();
    assert_eq!(
        stored[0].parameters,
        json!({ "ship_qty": 8 }),
        "the request's"
    );
}

/// Today's list adds `C`, which has no sales at all: the replay skips it (ruling B14) and
/// runs on `A` and `B` alone, end to end through the executor. The fake's `initialState`
/// refuses any list but `[A, B]`, so a run that handed the loaders the whole list fails.
#[tokio::test(flavor = "multi_thread")]
async fn backtest_run_skips_an_entity_with_no_history_and_replays_the_rest() {
    struct WithC;

    #[async_trait::async_trait]
    impl EntityLister for WithC {
        async fn list(&self, _: Uuid, _: Uuid, _: &EntitiesSpec) -> Result<Vec<String>, String> {
            Ok(vec!["A".into(), "B".into(), "C".into()])
        }

        async fn key_member(&self, _: Uuid, _: Uuid, _: &EntitiesSpec) -> Result<String, String> {
            Err("a backtest records nothing".into())
        }
    }

    let (db, w) = setup().await;
    with_backtest(&db, &w).await;
    let script = Arc::new(Script::default());
    *script.initial_stock.lock().unwrap() = 5.0;
    let run_id = seed::queue(&db, &w, "backtest").await;
    let host = Arc::new(FakeHost(script.clone()));
    let x = DecisionRunExecutor::new(
        db.clone(),
        host,
        Arc::new(NoDetailSink),
        Arc::new(WithC),
        crate::no_runtime::ports(),
    )
    .with_run_queue(crate::durable_run_queue::run_queue_arc())
    .with_series_readers(readers());
    let outcome = run(&x, &backtest_payload(&w, run_id)).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(&db, run_id).await;
    assert_eq!(r.status, "done", "error: {:?}", r.error);
    let report = r.backtest.expect("a backtest stores its report");

    let entities: Vec<&str> = (report["per_entity"].as_array().unwrap().iter())
        .map(|r| r["entity"].as_str().unwrap())
        .collect();
    assert_eq!(entities, ["A", "B"], "{report}");
    assert_eq!(report["total"][0]["actual"], json!(20.0), "A and B only");
    let skipped = report["skipped"].as_array().unwrap();
    assert_eq!(skipped.len(), 1, "{report}");
    assert_eq!(
        (&skipped[0]["entity"], &skipped[0]["reason"]),
        (&json!("C"), &json!("new"))
    );
}
