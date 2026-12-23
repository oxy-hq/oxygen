//! The backfill's origins, caps, monitor choice, issue instant and horizon. Its queue and
//! task are pinned in `oxy-api-metric-monitoring`'s integration group (`monitor_backfill`),
//! and its horizon mapping against the one writer in `oxy-api-airdynamic`'s.

use std::sync::Arc;

use chrono::{Duration, NaiveDate, TimeZone, Utc};
use oxy_airdynamic_wire::command::At;
use uuid::Uuid;

use super::*;
use crate::config::{
    Direction, Granularity, MonitorConfig, MonitorEntry, MonitorFilter, Sensitivity,
};
use crate::scored_points_tests::{Rows, weekly};

/// Store 7's revenue in Los Angeles, with a 3-day freshness.
fn store_7() -> MonitorEntry {
    MonitorEntry {
        measure: "store_sales.net_sales".into(),
        time_dimension: "store_sales.business_date".into(),
        granularity: Granularity::Day,
        lookback_days: 90,
        seasonality: Some(vec![7]),
        sensitivity: Sensitivity::Medium,
        label: Some("store 7 sales".into()),
        filters: vec![MonitorFilter {
            member: "stores.store_id".into(),
            values: vec!["7".into()],
        }],
        group_by: None,
        direction: Direction::Both,
        timezone: Some("America/Los_Angeles".into()),
        freshness: Some(std::time::Duration::from_secs(3 * 86_400)),
        week_start: None,
        record_forecasts: Some(true),
        grouped_by: None,
    }
}

/// `n` daily buckets ending the day before `end`, with a weekly shape.
fn rows_until(end: NaiveDate, n: usize) -> Vec<(String, f64)> {
    let first = end - Duration::days(n as i64);
    weekly(n)
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            let d = first + Duration::days(i as i64);
            (d.format("%Y-%m-%d").to_string(), v)
        })
        .collect()
}

/// The backfill of `monitor` whose one origin is `origin` (`now` one week later).
fn payload(monitor: MonitorEntry, origin: chrono::DateTime<Utc>, ahead: u32) -> BackfillPayload {
    BackfillPayload {
        workspace_id: Uuid::nil(),
        request: BackfillRequest {
            monitor: "store 7 sales".into(),
            origins: 1,
            every_days: 7,
            ahead,
        },
        monitor,
        now: origin + Duration::days(7),
    }
}

#[test]
fn origins_are_weekly_and_oldest_first() {
    let now = Utc.with_ymd_and_hms(2026, 12, 20, 3, 0, 0).unwrap();
    let mut req = BackfillRequest::new("m");
    req.origins = 3;
    assert_eq!(
        origins(now, &req),
        vec![
            now - Duration::days(21),
            now - Duration::days(14),
            now - Duration::days(7),
        ]
    );
    assert_eq!(origins(now, &BackfillRequest::new("m")).len(), 26);
    assert_eq!(
        origins(now, &BackfillRequest::new("m"))[0],
        now - Duration::days(26 * 7)
    );
}

/// At `now` = Mon 2026-07-27 12:00 in Los Angeles a 3-day freshness puts the watermark on
/// Fri 07-24, so the scan's last trusted bucket is Thu 07-23 and the backfill issues at the
/// start of Fri 07-24 in Los Angeles (07:00Z). Its first forward row is that day: the
/// spike's h = 1 is Airdynamic's horizon 0. No hold-out row is recorded.
#[tokio::test]
async fn a_backfill_row_is_issued_after_the_origins_last_trusted_bucket() {
    let origin = Utc.with_ymd_and_hms(2026, 7, 27, 19, 0, 0).unwrap();
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 7, 27).unwrap(),
        120,
    )));
    let cmds = commands_for(runner, &payload(store_7(), origin, 3))
        .await
        .expect("the backfill runs")
        .commands;
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    let issued = Utc.with_ymd_and_hms(2026, 7, 24, 7, 0, 0).unwrap();
    assert_eq!(cmds[0].issued_at_us, issued.timestamp_micros());
    let first = &cmds[0].rows[0];
    assert_eq!(
        first.at,
        At::PeriodStart {
            local: "2026-07-24T00:00:00".into()
        }
    );
    assert!(
        cmds[0].rows.iter().all(|r| r.issued_at_us.is_none()),
        "forward rows only: {cmds:?}"
    );
}

#[tokio::test]
async fn a_backfill_forecasts_ahead_steps() {
    let origin = Utc.with_ymd_and_hms(2026, 7, 27, 19, 0, 0).unwrap();
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 7, 27).unwrap(),
        120,
    )));
    let cmds = commands_for(runner, &payload(store_7(), origin, 14))
        .await
        .expect("the backfill runs")
        .commands;
    let rows = &cmds[0].rows;
    assert_eq!(rows.len(), 14, "{rows:?}");
    let days: Vec<String> = rows
        .iter()
        .map(|r| match &r.at {
            At::PeriodStart { local } => local[..10].to_string(),
            other => panic!("{other:?}"),
        })
        .collect();
    let want: Vec<String> = (0..14)
        .map(|i| {
            (NaiveDate::from_ymd_opt(2026, 7, 24).unwrap() + Duration::days(i))
                .format("%Y-%m-%d")
                .to_string()
        })
        .collect();
    assert_eq!(days, want);
}

/// Two origins a week apart: one command each, issued a week apart.
#[tokio::test]
async fn each_origin_records_its_own_command() {
    let now = Utc.with_ymd_and_hms(2026, 8, 10, 19, 0, 0).unwrap();
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(),
        150,
    )));
    let mut p = payload(store_7(), now, 2);
    p.now = now;
    p.request.origins = 2;
    let cmds = commands_for(runner, &p)
        .await
        .expect("the backfill runs")
        .commands;
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert_eq!(
        cmds[1].issued_at_us - cmds[0].issued_at_us,
        Duration::days(7).num_microseconds().unwrap()
    );
}

#[test]
fn caps_are_enforced() {
    let ok = BackfillRequest::new("m");
    assert_eq!((ok.origins, ok.every_days, ok.ahead), (26, 7, 14));
    assert!(ok.check().is_ok());
    let parsed: BackfillRequest = serde_json::from_str(r#"{"monitor":"m"}"#).unwrap();
    assert_eq!(parsed, ok, "the defaults");
    let at_caps = BackfillRequest {
        origins: 52,
        every_days: 28,
        ahead: 28,
        ..ok.clone()
    };
    assert!(at_caps.check().is_ok());
    for (bad, field) in [
        (
            BackfillRequest {
                origins: 53,
                ..ok.clone()
            },
            "origins",
        ),
        (
            BackfillRequest {
                origins: 0,
                ..ok.clone()
            },
            "origins",
        ),
        (
            BackfillRequest {
                every_days: 29,
                ..ok.clone()
            },
            "every_days",
        ),
        (
            BackfillRequest {
                every_days: 0,
                ..ok.clone()
            },
            "every_days",
        ),
        (
            BackfillRequest {
                ahead: 29,
                ..ok.clone()
            },
            "ahead",
        ),
        (
            BackfillRequest {
                ahead: 0,
                ..ok.clone()
            },
            "ahead",
        ),
    ] {
        let err = bad.check().expect_err(field);
        assert!(err.to_string().contains(field), "{err}");
    }
}

#[test]
fn select_names_one_recording_monitor() {
    let mut silent = store_7();
    silent.label = Some("silent".into());
    silent.record_forecasts = None;
    let mut monthly = store_7();
    monthly.label = Some("monthly".into());
    monthly.granularity = Granularity::Month;
    let mut twin = store_7();
    twin.label = None;
    twin.measure = "store_sales.units".into();
    let mut twin2 = twin.clone();
    twin2.filters.clear();
    let mut total = store_7();
    total.label = Some("total".into());
    total.filters.clear();
    let config = MonitorConfig {
        monitors: vec![store_7(), silent, monthly, twin, twin2, total],
        ..Default::default()
    };
    assert_eq!(
        select(&config, "store 7 sales").unwrap().label.as_deref(),
        Some("store 7 sales")
    );
    assert!(matches!(
        select(&config, "silent"),
        Err(BackfillError::NotRecording(_))
    ));
    assert!(matches!(
        select(&config, "monthly"),
        Err(BackfillError::Grain(_))
    ));
    assert!(matches!(
        select(&config, "store_sales.units"),
        Err(BackfillError::Ambiguous(_, 2))
    ));
    assert!(matches!(
        select(&config, "total"),
        Err(BackfillError::NoEntity(_))
    ));
    assert!(matches!(
        select(&config, "nope"),
        Err(BackfillError::NoSuchMonitor(_))
    ));
}

#[test]
fn only_a_read_or_the_queue_is_retryable() {
    use oxy_airlayer_compat::MetricTreeRunnerError;
    let read = BackfillError::Scan(ScanError::FetchSeries(MetricTreeRunnerError::Op(
        "x".into(),
    )));
    assert!(read.retryable());
    assert!(BackfillError::Queue(DbErr::Custom("down".into())).retryable());
    let fit = BackfillError::Scan(ScanError::Detect(crate::detect::DetectError::NoPeriods));
    assert!(!fit.retryable());
    assert!(!BackfillError::NotRecording("m".into()).retryable());
}

/// Stores 7 and 8 (`stores.store_id`), daily rows through 2026-08-09. Store 8's warehouse
/// answers an unparseable bucket label for any window ending before `bad_before`: its scan
/// fails with something other than a read. `stores` are the `group_by` values it answers.
struct TwoStores {
    stores: &'static [&'static str],
    rows: Vec<(String, f64)>,
    bad_before: &'static str,
}

#[async_trait::async_trait]
impl MetricTreeRunner for TwoStores {
    async fn load_layer(
        &self,
    ) -> Result<oxy_airlayer_compat::SemanticLayer, oxy_airlayer_compat::MetricTreeRunnerError>
    {
        Err(oxy_airlayer_compat::MetricTreeRunnerError::LayerLoad(
            "unused".into(),
        ))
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
    ) -> Result<
        oxy_airlayer_compat::engine::metric_tree_ops::ExplainResult,
        oxy_airlayer_compat::MetricTreeRunnerError,
    > {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        Err(oxy_airlayer_compat::MetricTreeRunnerError::Op(
            "unused".into(),
        ))
    }
    async fn run_opportunity(
        &self,
        _: String,
        _: String,
        _: (String, String),
        _: oxy_airlayer_compat::engine::metric_tree_ops::BenchmarkStatistic,
    ) -> Result<
        oxy_airlayer_compat::engine::metric_tree_ops::OpportunityResult,
        oxy_airlayer_compat::MetricTreeRunnerError,
    > {
        Err(oxy_airlayer_compat::MetricTreeRunnerError::Op(
            "unused".into(),
        ))
    }
    async fn get_dimension_values(
        &self,
        _: String,
        _: String,
        _: u32,
    ) -> Result<Vec<String>, oxy_airlayer_compat::MetricTreeRunnerError> {
        Ok(self.stores.iter().map(|s| s.to_string()).collect())
    }
    async fn run_time_series(
        &self,
        _: String,
        _: String,
        _: String,
        (_, end): (String, String),
        filters: Vec<oxy_airlayer_compat::engine::query::QueryFilter>,
        _: Option<String>,
    ) -> Result<Vec<(String, f64)>, oxy_airlayer_compat::MetricTreeRunnerError> {
        // bca: suppress(nargs) -- the MetricTreeRunner trait fixes this signature
        let store_8 = filters.iter().any(|f| f.values == ["8"]);
        if store_8 && end.as_str() < self.bad_before {
            return Ok(vec![("not a date".into(), 1.0)]);
        }
        Ok(self.rows.clone())
    }
}

/// Store 7's monitor grouped by store instead: segments 7 and 8.
fn by_store() -> MonitorEntry {
    let mut m = store_7();
    m.filters.clear();
    m.group_by = Some("stores.store_id".into());
    m
}

/// Two origins a week apart (07-27 and 08-03 in Los Angeles: windows ending 07-24 and 07-31).
fn two_origins() -> BackfillPayload {
    let now = Utc.with_ymd_and_hms(2026, 8, 10, 19, 0, 0).unwrap();
    let mut p = payload(by_store(), now, 2);
    p.now = now;
    p.request.origins = 2;
    p
}

fn stores_in(cmd: &RecordCommand) -> std::collections::BTreeSet<String> {
    cmd.rows
        .iter()
        .map(|r| r.dims["stores.store_id"].clone())
        .collect()
}

/// T10-a: store 8's scan fails at the older origin only. That (segment, origin) pair is
/// skipped and counted; store 7 still records at both origins, and store 8 at the newer.
#[tokio::test]
async fn a_segment_whose_scan_fails_at_one_origin_is_skipped() {
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(TwoStores {
        stores: &["7", "8"],
        rows: rows_until(NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(), 150),
        bad_before: "2026-07-28",
    });
    let Backfill {
        commands: cmds,
        summary,
    } = build_commands(runner, &two_origins())
        .await
        .expect("one failed pair does not fail the backfill");
    assert_eq!(
        summary,
        BackfillSummary {
            origins: 2,
            segments: 2,
            segments_recorded: 2,
            failed_scans: 1,
            fit_failures: 0,
            warming_up: 0,
            commands: 2,
            rows: 6,
        },
        "two steps ahead: store 7 at both origins, store 8 at the newer"
    );
    assert_eq!(cmds.len(), 2, "{cmds:?}");
    assert_eq!(stores_in(&cmds[0]), ["7".to_string()].into());
    assert_eq!(
        stores_in(&cmds[1]),
        ["7".to_string(), "8".to_string()].into()
    );
}

/// Every (segment, origin) pair failing is no backfill at all: the task fails, for good.
#[tokio::test]
async fn every_scan_failing_fails_the_backfill() {
    let mut p = two_origins();
    p.monitor = store_7();
    p.monitor.filters[0].values = vec!["8".into()];
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(TwoStores {
        stores: &["7", "8"],
        rows: rows_until(NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(), 150),
        bad_before: "9999-12-31",
    });
    let err = build_commands(runner, &p)
        .await
        .expect_err("nothing scanned");
    assert!(
        matches!(err, BackfillError::EveryScanFailed { pairs: 2, .. }),
        "{err}"
    );
    assert!(!err.retryable(), "{err}");
}

/// T10 #2: a backfill that builds no command (every segment too young to forecast) fails for
/// good and says so with its counts, rather than ending done with nothing queued.
#[tokio::test]
async fn a_backfill_that_records_nothing_fails() {
    let origin = Utc.with_ymd_and_hms(2026, 7, 27, 19, 0, 0).unwrap();
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 7, 27).unwrap(),
        5,
    )));
    let err = build_commands(runner, &payload(store_7(), origin, 3))
        .await
        .expect_err("a warming-up segment forecasts nothing");
    let BackfillError::RecordedNothing(summary) = &err else {
        panic!("{err}");
    };
    assert_eq!(
        (
            summary.segments,
            summary.segments_recorded,
            summary.warming_up
        ),
        (1, 0, 1),
        "{summary:?}"
    );
    assert_eq!((summary.commands, summary.rows), (0, 0), "{summary:?}");
    assert!(!err.retryable(), "{err}");
    assert!(
        err.to_string()
            .starts_with("the backfill recorded nothing: 0 of 1 segments"),
        "{err}"
    );
}

/// A `group_by` whose dimension has no values has no segment to refit: recorded nothing.
#[tokio::test]
async fn a_backfill_with_no_segments_fails() {
    let runner: Arc<dyn MetricTreeRunner> = Arc::new(TwoStores {
        stores: &[],
        rows: vec![],
        bad_before: "",
    });
    let err = build_commands(runner, &two_origins())
        .await
        .expect_err("no segment, no command");
    assert!(
        matches!(&err, BackfillError::RecordedNothing(s) if s.segments == 0),
        "{err}"
    );
    assert!(!err.retryable(), "{err}");
}
