//! The monitor's record commands: the hash, the horizon, the rows and the
//! policy. The scan that queues them is pinned in `oxy-api-metric-monitoring`'s
//! integration group (`airdynamic_record`), against the real queue.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use oxy_airdynamic_wire::command::{
    At, Dist, MONITOR_PRODUCER, RECORD_BACKOFF_INITIAL_MS, RECORD_BACKOFF_MAX_MS,
    RECORD_MAX_RETRIES, RECORD_RETRYABLE,
};
use oxy_airdynamic_wire::world::Step;
use uuid::Uuid;

use super::{Skipped, build, commands, config_hash, record_policy, steps_ahead};
use crate::config::{Direction, Granularity, MonitorEntry, MonitorFilter, Sensitivity, WeekStart};
use crate::detect::{INTERVAL_LEVEL, ScoredPoint};
use crate::scored_points_tests::{Rows, weekly};
use crate::service::{Coverage, MonitorOutcome, scan_one};

/// The recording monitor as declared: no `group_by`, no filter.
fn bare() -> MonitorEntry {
    MonitorEntry {
        measure: "store_sales.net_sales".into(),
        time_dimension: "store_sales.business_date".into(),
        granularity: Granularity::Day,
        lookback_days: 90,
        seasonality: Some(vec![7]),
        sensitivity: Sensitivity::Medium,
        label: None,
        filters: vec![],
        group_by: None,
        direction: Direction::Both,
        timezone: Some("Australia/Sydney".into()),
        freshness: Some(std::time::Duration::from_secs(2 * 86_400)),
        week_start: None,
        record_forecasts: Some(true),
        grouped_by: None,
    }
}

/// [`bare`]'s segment for store 7, as a `group_by: stores.store_id` scan fans it out: its rows
/// name the one entity `{stores.store_id: 7}`.
fn entry() -> MonitorEntry {
    bare().segment_for("stores.store_id", "7".into())
}

fn dims(value: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("stores.store_id".to_string(), value.to_string())])
}

fn point(at: DateTime<Utc>, expected: f64) -> ScoredPoint {
    ScoredPoint {
        period_start: at,
        expected,
        lower: expected - 1.0,
        upper: expected + 1.0,
    }
}

fn outcome(
    entry: MonitorEntry,
    holdout: Vec<ScoredPoint>,
    ahead: Vec<ScoredPoint>,
) -> MonitorOutcome {
    MonitorOutcome {
        entry,
        anomalies: vec![],
        coverage: Coverage {
            measured: 90,
            required: 28,
        },
        test_start: holdout.first().map(|p| p.period_start),
        holdout,
        ahead,
    }
}

/// `n` daily buckets ending the day before `end`.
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

fn sydney_now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 20, 3, 0, 0).unwrap()
}

/// The Sydney monitor scanned at `sydney_now`, with its R8 horizon.
async fn sydney_outcome() -> MonitorOutcome {
    let e = entry();
    let runner = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
        90,
    )));
    let scan = scan_one(runner, &e, sydney_now(), None, steps_ahead(&e))
        .await
        .unwrap();
    let mut o = outcome(e, scan.holdout, scan.ahead);
    o.test_start = scan.test_start;
    o
}

/// A monitor grouped by store, with one fixed filter.
fn grouped() -> MonitorEntry {
    let mut e = bare();
    e.filters = vec![MonitorFilter {
        member: "stores.region".into(),
        values: vec!["west".into()],
    }];
    e
}

#[test]
fn config_hash_golden() {
    assert_eq!(
        config_hash(&grouped(), Some("stores.store_id")),
        "35837f3fbade2030fa0be2fb52d1a7d6"
    );
}

#[test]
fn config_hash_ignores_sensitivity_and_notify() {
    let base = config_hash(&grouped(), Some("stores.store_id"));
    // Notify is file-level and never reaches an entry, so it cannot move the
    // hash; the entry's gating and wording fields must not either.
    let mut gated = grouped();
    gated.sensitivity = Sensitivity::High;
    gated.direction = Direction::Decrease;
    gated.label = Some("Net sales".into());
    gated.record_forecasts = Some(false);
    assert_eq!(config_hash(&gated, Some("stores.store_id")), base);

    // A segment's group value is the entity, not the model: every segment of
    // one monitor hashes as the monitor.
    for store in ["7", "8"] {
        let segment = grouped().segment_for("stores.store_id", store.into());
        let (monitor, group_by) = super::declared(&segment);
        assert_eq!(config_hash(&monitor, group_by.as_deref()), base, "{store}");
    }

    // Every hashed field moves it.
    type Edit = fn(&mut MonitorEntry);
    let edits: [(&str, Edit); 9] = [
        ("measure", |e| e.measure = "store_sales.orders".into()),
        ("time_dimension", |e| {
            e.time_dimension = "store_sales.t".into()
        }),
        ("granularity", |e| e.granularity = Granularity::Week),
        ("filter", |e| e.filters[0].values = vec!["east".into()]),
        ("lookback", |e| e.lookback_days = 400),
        ("seasonality", |e| e.seasonality = Some(vec![7, 30])),
        ("timezone", |e| e.timezone = Some("UTC".into())),
        ("freshness", |e| {
            e.freshness = Some(std::time::Duration::from_secs(86_400))
        }),
        ("week_start", |e| e.week_start = Some(WeekStart::Sunday)),
    ];
    for (name, edit) in edits {
        let mut e = grouped();
        edit(&mut e);
        assert_ne!(config_hash(&e, Some("stores.store_id")), base, "{name}");
    }
    assert_ne!(
        config_hash(&grouped(), Some("stores.city")),
        base,
        "group_by"
    );
    assert_ne!(config_hash(&grouped(), None), base, "ungrouped");
}

#[test]
fn two_segments_of_one_monitor_are_one_command() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let segment = |store: &str| {
        let e = bare().segment_for("stores.store_id", store.into());
        outcome(
            e,
            vec![point(at, 1.0)],
            vec![point(at + Duration::days(1), 2.0)],
        )
    };
    let cmds = commands(Uuid::nil(), &[segment("8"), segment("7")], at);
    assert_eq!(cmds.len(), 1);
    let got: Vec<_> = cmds[0].rows.iter().map(|r| r.dims.clone()).collect();
    assert_eq!(got, vec![dims("7"), dims("7"), dims("8"), dims("8")]);
    let (monitor, group_by) = super::declared(&entry());
    assert_eq!(
        cmds[0].config_hash,
        config_hash(&monitor, group_by.as_deref())
    );
}

#[test]
fn a_week_monitor_records_on_monday_weeks() {
    let mut weekly = entry();
    weekly.granularity = Granularity::Week;
    weekly.seasonality = Some(vec![4]);
    // ceil(2d / 7d) + the week test window.
    assert_eq!(steps_ahead(&weekly), 1 + 1);
    // Sydney midnight on Monday the 14th and the 21st.
    let monday = Utc.with_ymd_and_hms(2026, 12, 13, 13, 0, 0).unwrap();
    let next = Utc.with_ymd_and_hms(2026, 12, 20, 13, 0, 0).unwrap();
    let o = outcome(weekly, vec![point(monday, 1.0)], vec![point(next, 2.0)]);
    let cmds = commands(Uuid::nil(), &[o], sydney_now());
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].grain.step, Step::Week);
    // `sydney_now` is Sunday the 20th locally, in the week of Monday the 14th.
    assert_eq!(cmds[0].issued_at_us, monday.timestamp_micros());
    assert!(
        matches!(&cmds[0].rows[1].at, At::PeriodStart { local } if local == "2026-12-21T00:00:00")
    );
}

#[test]
fn the_cutoff_is_the_first_test_bucket_even_without_its_row() {
    let first = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let second = first + Duration::days(1);
    // The first test bucket's point was dropped, so the hold-out starts later.
    let mut o = outcome(entry(), vec![point(second, 1.0)], vec![]);
    o.test_start = Some(first);
    let cmds = commands(Uuid::nil(), &[o], second);
    assert_eq!(cmds[0].rows.len(), 1);
    assert_eq!(cmds[0].rows[0].issued_at_us, Some(first.timestamp_micros()));
}

#[test]
fn a_segment_with_no_rows_does_not_shadow_its_twin() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let mut louder = entry();
    louder.sensitivity = Sensitivity::High;
    let empty = outcome(entry(), vec![point(at, f64::NAN)], vec![]);
    let full = outcome(louder, vec![point(at, 1.0)], vec![]);
    let cmds = commands(Uuid::nil(), &[empty, full], at);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].rows.len(), 1);
}

#[tokio::test]
async fn forward_rows_are_issued_at_the_step_start() {
    let e = entry();
    assert_eq!(
        steps_ahead(&e),
        2 + 7,
        "ceil(2d / 1d) + the day test window"
    );
    let cmds = commands(Uuid::nil(), &[sydney_outcome().await], sydney_now());
    assert_eq!(cmds.len(), 1);
    let cmd = &cmds[0];
    let midnight_20th = Utc.with_ymd_and_hms(2026, 12, 19, 13, 0, 0).unwrap();
    assert_eq!(cmd.issued_at_us, midnight_20th.timestamp_micros());
    assert_eq!(cmd.producer, MONITOR_PRODUCER);
    assert_eq!(cmd.model_version, "1");
    assert_eq!(cmd.grain.step, Step::Day);
    assert_eq!(cmd.grain.timezone.as_deref(), Some("Australia/Sydney"));

    let forward: Vec<_> = cmd
        .rows
        .iter()
        .filter(|r| r.issued_at_us.is_none())
        .collect();
    assert_eq!(forward.len(), 9);
    // The freshness watermark is the 18th, so the 17th is the last complete
    // bucket and the forecast starts on the 18th.
    let locals: Vec<_> = forward
        .iter()
        .map(|r| match &r.at {
            At::PeriodStart { local } => local.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(locals.first(), Some(&"2026-12-18T00:00:00"));
    assert_eq!(locals.last(), Some(&"2026-12-26T00:00:00"));
    for r in &cmd.rows {
        assert_eq!(r.series, "store_sales.net_sales");
        assert!(matches!(r.dist, Dist::NormalBand { level, .. } if level == INTERVAL_LEVEL));
    }
}

#[tokio::test]
async fn holdout_rows_carry_the_training_cutoff() {
    let o = sydney_outcome().await;
    assert_eq!(o.test_start, o.holdout.first().map(|p| p.period_start));
    let cmds = commands(Uuid::nil(), &[o], sydney_now());
    let held: Vec<_> = cmds[0]
        .rows
        .iter()
        .filter(|r| r.issued_at_us.is_some())
        .collect();
    assert_eq!(held.len(), 7);
    // The first test bucket is the 11th (7 buckets ending on the 17th), whose
    // local midnight is 13:00 UTC on the 10th.
    let cutoff = Utc.with_ymd_and_hms(2026, 12, 10, 13, 0, 0).unwrap();
    for r in &held {
        assert_eq!(r.issued_at_us, Some(cutoff.timestamp_micros()));
    }
    assert!(matches!(&held[0].at, At::PeriodStart { local } if local == "2026-12-11T00:00:00"));
}

#[test]
fn month_and_sunday_week_monitors_enqueue_nothing() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let mut month = entry();
    month.granularity = Granularity::Month;
    let mut sunday = entry();
    sunday.granularity = Granularity::Week;
    sunday.week_start = Some(WeekStart::Sunday);
    // Configured Monday, but the warehouse labelled the buckets Sunday.
    let mut mislabelled = entry();
    mislabelled.granularity = Granularity::Week;
    mislabelled.timezone = None;
    let sunday_at = Utc.with_ymd_and_hms(2026, 11, 29, 0, 0, 0).unwrap();

    assert_eq!(steps_ahead(&month), 0);
    assert_eq!(steps_ahead(&sunday), 0);
    let outcomes = [
        outcome(month, vec![point(at, 1.0)], vec![]),
        outcome(sunday, vec![point(at, 1.0)], vec![]),
        outcome(mislabelled, vec![point(sunday_at, 1.0)], vec![]),
    ];
    assert!(commands(Uuid::nil(), &outcomes, at).is_empty());
}

/// An ungrouped monitor with no filter has empty `dims`, which name no entity: the router
/// would skip every row (`no_entity`), so no command is built and no forward fit runs.
#[test]
fn ungrouped_monitor_has_empty_dims() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    assert_eq!(steps_ahead(&bare()), 0, "no forward fit");
    let ungrouped = outcome(bare(), vec![point(at, 1.0)], vec![point(at, 2.0)]);
    let (cmds, skipped) = build(Uuid::nil(), &[ungrouped], super::Issue::Live(at));
    assert!(cmds.is_empty(), "{cmds:?}");
    assert_eq!(
        skipped,
        Skipped {
            ungrouped: 1,
            ..Skipped::default()
        }
    );

    let cmds = commands(
        Uuid::nil(),
        &[outcome(entry(), vec![point(at, 1.0)], vec![])],
        at,
    );
    assert_eq!(cmds[0].rows[0].dims, dims("7"));

    // Two stores at once: no one entity, so nothing is recorded.
    let mut both = bare();
    both.filters = vec![MonitorFilter {
        member: "stores.store_id".into(),
        values: vec!["7".into(), "8".into()],
    }];
    assert!(
        commands(
            Uuid::nil(),
            &[outcome(both, vec![point(at, 1.0)], vec![])],
            at
        )
        .is_empty()
    );
}

#[test]
fn a_monitor_that_does_not_record_and_one_with_nothing_scored_queue_nothing() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let mut silent = entry();
    silent.record_forecasts = None;
    assert_eq!(steps_ahead(&silent), 0);
    let outcomes = [
        outcome(silent, vec![point(at, 1.0)], vec![]),
        outcome(entry(), vec![], vec![]),
    ];
    assert!(commands(Uuid::nil(), &outcomes, at).is_empty());
}

#[test]
fn identical_configs_record_once() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let mut louder = entry();
    louder.sensitivity = Sensitivity::High;
    let outcomes = [
        outcome(entry(), vec![point(at, 1.0)], vec![]),
        outcome(louder, vec![point(at, 1.0)], vec![]),
    ];
    let cmds = commands(Uuid::nil(), &outcomes, at);
    assert_eq!(cmds.len(), 1);
    assert_eq!(cmds[0].rows.len(), 1);
}

#[test]
fn the_record_policy_matches_the_wire_constants() {
    let policy = record_policy();
    let retry = policy.retry.expect("a record command retries");
    assert_eq!(retry.max_retries, RECORD_MAX_RETRIES);
    assert_eq!(retry.retry_on, vec![RECORD_RETRYABLE.to_string()]);
    assert!(matches!(
        retry.backoff,
        agentic_core::delegation::BackoffStrategy::Exponential {
            initial_delay_ms: RECORD_BACKOFF_INITIAL_MS,
            max_delay_ms: RECORD_BACKOFF_MAX_MS,
        }
    ));
    assert!(policy.fallback_targets.is_empty());
}

#[test]
fn non_finite_points_are_dropped() {
    let at = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap();
    let next = at + Duration::days(1);
    let mut unbounded = point(next, 2.0);
    unbounded.upper = f64::INFINITY;
    let o = outcome(
        entry(),
        vec![point(at, 1.0), point(next, f64::NAN)],
        vec![unbounded],
    );
    let cmds = commands(Uuid::nil(), &[o], at);
    assert_eq!(cmds[0].rows.len(), 1);
    assert!(serde_json::to_string(&cmds[0]).is_ok());
}

/// A scan of a monitor that does not record never runs the forward fit; one
/// that records does.
#[tokio::test]
async fn a_silent_scan_never_forecasts_ahead() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".monitor.yml");
    let now = Utc.with_ymd_and_hms(2026, 7, 27, 19, 0, 0).unwrap();
    let runner = Arc::new(Rows(rows_until(
        NaiveDate::from_ymd_opt(2026, 7, 27).unwrap(),
        90,
    )));
    let yaml = "monitors:\n  - measure: x.y\n    time_dimension: x.t\n    seasonality: [7]\n";
    // One store: a `{x.store: 7}` entity to record under.
    let store = "    filters: [{ member: x.store, values: [\"7\"] }]\n";

    std::fs::write(&path, yaml).unwrap();
    crate::scored::FITS.with(|f| f.set(0));
    let scan = crate::scan_workspace(
        runner.clone(),
        &path,
        now,
        crate::ScanScope::all(),
        &Default::default(),
    )
    .await
    .unwrap();
    assert!(scan.outcomes[0].ahead.is_empty());
    assert_eq!(
        crate::scored::FITS.with(|f| f.get()),
        1,
        "the hold-out fit only"
    );
    assert!(commands(Uuid::nil(), &scan.outcomes, now).is_empty());

    // Recording, but ungrouped with no filter: no entity, so no forward fit either.
    std::fs::write(&path, format!("record_forecasts: true\n{yaml}")).unwrap();
    crate::scored::FITS.with(|f| f.set(0));
    let scan = crate::scan_workspace(
        runner.clone(),
        &path,
        now,
        crate::ScanScope::all(),
        &Default::default(),
    )
    .await
    .unwrap();
    assert!(scan.outcomes[0].ahead.is_empty());
    assert_eq!(crate::scored::FITS.with(|f| f.get()), 1, "ungrouped");
    assert!(commands(Uuid::nil(), &scan.outcomes, now).is_empty());

    std::fs::write(&path, format!("record_forecasts: true\n{yaml}{store}")).unwrap();
    let scan = crate::scan_workspace(
        runner,
        &path,
        now,
        crate::ScanScope::all(),
        &Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        scan.outcomes[0].ahead.len(),
        7,
        "the day test window, no freshness"
    );
    assert_eq!(commands(Uuid::nil(), &scan.outcomes, now).len(), 1);
}
