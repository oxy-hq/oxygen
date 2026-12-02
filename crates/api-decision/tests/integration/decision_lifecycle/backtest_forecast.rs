//! Ruling B10: in a backtest, a `forecast` input's frozen view never reads its `measure` over
//! the window (the realized actual). With `error_measure` the policies see the past
//! forecasts; without, the input is left out of the view and the report names it.

use oxy_api_decision::decision::inputs::SeriesQuery;
use std::collections::BTreeMap;
use std::sync::Arc;

use agentic_core::delegation::TaskOutcome;
use chrono::{Duration, NaiveDateTime, Utc};
use oxy_api_decision::decision::Mode;
use oxy_api_decision::decision::inputs::{SeriesReader, SeriesReaders};
use sea_orm::{ConnectionTrait, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};

use super::backtest::window;
use super::fake::Script;
use super::harness::{executor, payload, row, run, setup};
use super::seed::{self, World};

/// What a policy may never be shown: every actual inside the window is at least this.
const REALIZED: f64 = 1000.0;
/// Every past forecast (`sales.forecast`).
const PAST_FORECAST: f64 = 7.0;

fn today() -> NaiveDateTime {
    Utc::now().date_naive().and_hms_opt(0, 0, 0).unwrap()
}

/// `sales.units` is 2 a day before the window and `REALIZED + k` from its start on (the
/// realized actuals); `sales.forecast` is `PAST_FORECAST` every day; `sales.sold` is the
/// actual, for the compare.
struct Realized;

#[async_trait::async_trait]
impl SeriesReader for Realized {
    async fn series(
        &self,
        q: SeriesQuery<'_>,
    ) -> Result<BTreeMap<String, Vec<(NaiveDateTime, f64)>>, String> {
        let SeriesQuery {
            measure,
            time_dimension: _,
            entity_key: _,
            granularity: _,
            period: (start, end),
            filter: _,
        } = q;
        let window_start = today() - Duration::days(10);
        let value = |t: NaiveDateTime| match measure {
            "sales.forecast" => PAST_FORECAST,
            _ if t >= window_start => REALIZED + (t - window_start).num_days() as f64,
            _ => 2.0,
        };
        let rows: Vec<_> = (1..=120)
            .map(|k| today() - Duration::days(k))
            .filter(|t| *t >= start && *t < end)
            .map(|t| (t, value(t)))
            .collect();
        Ok(["A", "B"].map(|e| (e.to_string(), rows.clone())).into())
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

/// The seeded decision with `demand` a `forecast` input (`extra` its error model) and a
/// backtest comparing `sold` with `sales.sold`.
async fn forecast_demand(db: &DatabaseConnection, w: &World, extra: Value) {
    let mut def = seed::definition();
    let mut demand = json!({
        "source": "forecast",
        "measure": "sales.units",
        "time_dimension": "day",
    });
    demand
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    def["inputs"]["demand"] = demand;
    def["backtest"] = json!({ "time_dimension": "day", "compare": { "sold": "sales.units" } });
    db.execute_raw(Statement::from_sql_and_values(
        DatabaseBackend::Postgres,
        "UPDATE decision_definitions SET definition = $1 WHERE revision_id = $2 AND name = $3",
        [def.into(), w.revision.into(), seed::DECISION.into()],
    ))
    .await
    .expect("make demand a forecast");
}

/// A backtest's report and the forecast series its policy was handed.
async fn replayed(db: &DatabaseConnection, w: &World) -> (Value, BTreeMap<String, Vec<f64>>) {
    let script = Arc::new(Script::default());
    let run_id = seed::queue(db, w, "backtest").await;
    let mut p = payload(w, run_id, Mode::Backtest);
    p.window = Some(window());
    let readers: SeriesReaders = Arc::new(|_| Box::new(Realized));
    let x = executor(db, &script).with_series_readers(readers);
    let outcome = run(&x, &p).await;
    assert!(matches!(outcome, TaskOutcome::Done { .. }), "{outcome:?}");
    let r = row(db, run_id).await;
    let seen = script.seen_forecast.lock().unwrap().clone();
    (r.backtest.expect("a report"), seen)
}

fn assert_nothing_realized(seen: &BTreeMap<String, Vec<f64>>) {
    for (series, values) in seen {
        assert!(
            values.iter().all(|v| *v < REALIZED),
            "the policy saw a value from the window in `{series}`: {values:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn backtest_forecast_without_error_measure_is_left_out_of_the_view() {
    let (db, w) = setup().await;
    forecast_demand(&db, &w, json!({ "spread": { "relative": 0.1 } })).await;
    let (report, seen) = replayed(&db, &w).await;
    assert!(
        seen.keys()
            .all(|k| k != "demand" && !k.starts_with("demand.")),
        "no `demand` series reaches the policies: {seen:?}"
    );
    assert_eq!(report["notes"]["forecast_view_omitted"], json!(["demand"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn backtest_forecast_view_is_the_past_forecasts() {
    let (db, w) = setup().await;
    forecast_demand(&db, &w, json!({ "error_measure": "sales.forecast" })).await;
    let (report, seen) = replayed(&db, &w).await;
    assert_eq!(
        seen.get("demand"),
        Some(&vec![PAST_FORECAST; 2 * 4]),
        "the point is the past forecasts, 2 entities × 4 steps: {seen:?}"
    );
    assert_eq!(report["notes"]["forecast_view_omitted"], json!([]));
}

/// Whatever the forecast input's error model, a policy recording what it saw never sees a
/// value dated at or after the window's start.
#[tokio::test(flavor = "multi_thread")]
async fn backtest_policy_never_sees_a_value_from_the_window() {
    let (db, w) = setup().await;
    for extra in [
        json!({ "error_measure": "sales.forecast" }),
        json!({ "spread": { "relative": 0.1 } }),
    ] {
        forecast_demand(&db, &w, extra).await;
        let (_, seen) = replayed(&db, &w).await;
        assert_nothing_realized(&seen);
    }
}
