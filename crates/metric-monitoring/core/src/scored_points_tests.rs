//! The scored hold-out points and the forecast ahead: what `detect` and
//! `scan_one` keep besides the anomalies.

use std::sync::Arc;

use chrono::{Duration, NaiveDate, TimeZone, Utc};
use oxy_airlayer_compat::{MetricTreeRunner, MetricTreeRunnerError};

use crate::config::{Direction, Granularity, MonitorEntry, Sensitivity};
use crate::detect::{DetectInputs, INTERVAL_LEVEL, Observation, detect, forecast_ahead};
use crate::scored::{ScoredPoint, holdout_points};
use crate::service::scan_one;

/// Weekly-seasonal values with a small deterministic wobble, so the fit has a
/// nonzero residual to size its interval from.
pub(crate) fn weekly(n: usize) -> Vec<f64> {
    (0..n)
        .map(|i| {
            let season = 10.0 * (2.0 * std::f64::consts::PI * (i % 7) as f64 / 7.0).sin();
            let wobble = ((i * 37 % 11) as f64 - 5.0) * 0.4;
            100.0 + season + wobble
        })
        .collect()
}

fn entry() -> MonitorEntry {
    MonitorEntry {
        measure: "x.y".into(),
        time_dimension: "x.t".into(),
        granularity: Granularity::Day,
        lookback_days: 90,
        seasonality: Some(vec![7]),
        sensitivity: Sensitivity::Medium,
        label: None,
        filters: vec![],
        group_by: None,
        direction: Direction::Both,
        timezone: None,
        freshness: None,
        week_start: None,
        record_forecasts: None,
        grouped_by: None,
    }
}

#[test]
fn detect_returns_every_holdout_point() {
    let base = Utc.with_ymd_and_hms(2024, 1, 1, 0, 0, 0).unwrap();
    let mut values = weekly(70);
    *values.last_mut().unwrap() *= 10.0;
    let series: Vec<Observation> = values
        .iter()
        .enumerate()
        .map(|(i, v)| Observation::measured(base + Duration::days(i as i64), *v))
        .collect();
    let detection = detect(DetectInputs {
        series: &series,
        seasonal_periods: vec![7],
        test_window: 7,
        sensitivity: Sensitivity::Medium,
        interval_level: INTERVAL_LEVEL,
        continuation: None,
    })
    .unwrap();
    assert_eq!(detection.holdout.len(), 7);
    assert_eq!(detection.anomalies.len(), 1);
    assert_eq!(detection.holdout[0].period_start, series[63].timestamp);
    for p in &detection.holdout {
        assert!(p.lower <= p.expected && p.expected <= p.upper);
    }
}

#[test]
fn forecast_ahead_matches_the_fit() {
    let points = forecast_ahead(&weekly(84), &entry(), 14, INTERVAL_LEVEL).unwrap();
    assert_eq!(points.len(), 14);
    for (expected, lower, upper) in points {
        assert!(
            lower < expected && expected < upper,
            "{lower} {expected} {upper}"
        );
    }
}

pub(crate) struct Rows(pub(crate) Vec<(String, f64)>);

#[async_trait::async_trait]
impl MetricTreeRunner for Rows {
    async fn load_layer(
        &self,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, MetricTreeRunnerError> {
        Err(MetricTreeRunnerError::LayerLoad("unused".into()))
    }
    async fn list_databases(&self) -> Vec<oxy_airlayer_compat::DatabaseConfig> {
        vec![]
    }
    async fn run_explain(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: (String, String),
        _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
        _: oxy_airlayer_compat::engine::metric_tree_ops::ExplainConfig,
    ) -> Result<oxy_airlayer_compat::engine::metric_tree_ops::ExplainResult, MetricTreeRunnerError>
    {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        Err(MetricTreeRunnerError::Op("unused".into()))
    }
    async fn run_opportunity(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: oxy_airlayer_compat::engine::metric_tree_ops::BenchmarkStatistic,
    ) -> Result<
        oxy_airlayer_compat::engine::metric_tree_ops::OpportunityResult,
        MetricTreeRunnerError,
    > {
        Err(MetricTreeRunnerError::Op("unused".into()))
    }
    async fn get_dimension_values(
        &self,
        _: String,
        _: String,
        _: u32,
    ) -> Result<Vec<String>, MetricTreeRunnerError> {
        Ok(vec![])
    }
    async fn run_time_series(
        &self,
        _: String,
        _: String,
        _: String,
        _: (String, String),
        _: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
        _: Option<String>,
    ) -> Result<Vec<(String, f64)>, MetricTreeRunnerError> {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        Ok(self.0.clone())
    }
}

/// `n` complete daily buckets ending the day before 2026-07-27.
fn rows(n: usize) -> Vec<(String, f64)> {
    let first = NaiveDate::from_ymd_opt(2026, 7, 27).unwrap() - Duration::days(n as i64);
    weekly(n)
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let d = first + Duration::days(i as i64);
            (d.format("%Y-%m-%d").to_string(), v)
        })
        .collect()
}

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 7, 27, 19, 0, 0).unwrap()
}

#[tokio::test]
async fn no_ahead_when_not_recording() {
    let runner = Arc::new(Rows(rows(90)));
    crate::scored::FITS.with(|f| f.set(0));
    let scan = scan_one(runner.clone(), &entry(), now(), None, 0)
        .await
        .unwrap();
    assert!(scan.ahead.is_empty());
    assert_eq!(scan.holdout.len(), 7);
    assert_eq!(
        crate::scored::FITS.with(|f| f.get()),
        1,
        "only the hold-out fit runs"
    );

    crate::scored::FITS.with(|f| f.set(0));
    let scan = scan_one(runner, &entry(), now(), None, 3).await.unwrap();
    assert_eq!(
        crate::scored::FITS.with(|f| f.get()),
        2,
        "recording adds the forward fit"
    );
    let starts: Vec<_> = scan.ahead.iter().map(|p| p.period_start).collect();
    let first = Utc.with_ymd_and_hms(2026, 7, 27, 0, 0, 0).unwrap();
    assert_eq!(
        starts,
        vec![first, first + Duration::days(1), first + Duration::days(2)],
        "the calendar steps on from the last complete bucket"
    );
}

#[tokio::test]
async fn coverage_gated_series_has_no_points() {
    let runner = Arc::new(Rows(rows(10)));
    let scan = scan_one(runner, &entry(), now(), None, 14).await.unwrap();
    assert!(scan.coverage.is_warming_up());
    assert!(scan.holdout.is_empty());
    assert!(scan.ahead.is_empty());
}

#[tokio::test]
async fn a_failed_forward_fit_keeps_the_scan() {
    let runner = Arc::new(Rows(rows(90)));
    crate::scored::FAIL_AHEAD.with(|f| f.set(true));
    let scan = scan_one(runner, &entry(), now(), None, 3).await;
    crate::scored::FAIL_AHEAD.with(|f| f.set(false));
    let scan = scan.expect("a failed forecast must not fail the scan");
    assert!(scan.ahead.is_empty());
    assert_eq!(scan.holdout.len(), 7, "the hold-out points survive");
}

#[test]
fn non_finite_points_are_dropped() {
    let at = Utc.with_ymd_and_hms(2026, 7, 27, 0, 0, 0).unwrap();
    let point = |expected, lower, upper| ScoredPoint {
        period_start: at,
        expected,
        lower,
        upper,
    };
    let obs = [Observation::measured(at, 1.0)];
    let bounded = augurs_core::Forecast {
        point: vec![1.0],
        intervals: None,
    };
    assert!(
        holdout_points(&obs, &bounded).is_empty(),
        "no interval is unbounded"
    );
    assert!(point(1.0, 0.0, 2.0).finite().is_some());
    assert!(point(f64::NAN, 0.0, 2.0).finite().is_none());
    assert!(point(1.0, f64::NEG_INFINITY, 2.0).finite().is_none());
}
