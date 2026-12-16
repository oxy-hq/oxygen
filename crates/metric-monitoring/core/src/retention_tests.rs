//! What the anomaly retention sweep deletes, decided without a database. The
//! statements themselves run against Postgres in
//! `oxy-api-metric-monitoring`'s `tests/integration/anomaly_retention.rs`.

use chrono::{DateTime, Datelike, Duration, Months, NaiveDate, TimeZone, Utc};
use uuid::Uuid;

use super::*;

const WINDOW: u32 = 90;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 16, 12, 0, 0).unwrap()
}

fn days_ago(days: i64) -> DateTime<Utc> {
    now() - Duration::days(days)
}

/// A closed event of `granularity`, last touched and last about a period that
/// ended `touched` and `ended` days ago.
fn closed(granularity: &str, touched: i64, ended: i64) -> EventSummary {
    EventSummary {
        has_new: false,
        last_touched: days_ago(touched),
        newest_period_end: days_ago(ended),
        granularities: vec![granularity.to_string()],
    }
}

fn expires(event: &EventSummary) -> bool {
    expired(event, &Cutoffs::at(now(), WINDOW))
}

#[test]
fn a_closed_daily_event_past_the_window_expires() {
    assert!(expires(&closed("day", 91, 95)));
    assert!(expires(&closed("week", 91, 95)));
}

#[test]
fn an_event_with_a_new_bucket_is_never_deleted() {
    let mut event = closed("day", 400, 400);
    event.has_new = true;
    assert!(!expires(&event));
}

/// The 90 days run from when the insight was closed (or a scan last re-scored
/// one of its buckets), not from the period it is about.
#[test]
fn an_event_touched_within_the_window_is_kept() {
    assert!(!expires(&closed("day", 89, 400)));
    assert!(
        !expires(&closed("day", 90, 400)),
        "the cutoff itself is kept"
    );
}

#[test]
fn an_event_about_a_period_inside_the_window_is_kept() {
    assert!(!expires(&closed("day", 91, 89)));
}

/// A monthly event can be continued by a bucket three months on, which the
/// ledger would still announce, so it waits for its horizon, not the window.
#[test]
fn a_monthly_event_waits_for_its_continuation_horizon() {
    assert_eq!(continuation_horizon_days("month"), Some(138));
    assert!(!expires(&closed("month", 120, 100)));
    assert!(!expires(&closed("month", 120, 137)));
    assert!(expires(&closed("month", 120, 139)));
}

#[test]
fn daily_and_weekly_horizons_fall_inside_the_window() {
    assert_eq!(continuation_horizon_days("day"), Some(48));
    assert_eq!(continuation_horizon_days("week"), Some(66));
    let cutoffs = Cutoffs::at(now(), WINDOW);
    assert_eq!(cutoffs.period_ended_before("day"), days_ago(90));
    assert_eq!(cutoffs.period_ended_before("week"), days_ago(90));
    assert_eq!(cutoffs.period_ended_before("month"), days_ago(138));
}

#[test]
fn a_window_longer_than_the_horizon_wins() {
    let cutoffs = Cutoffs::at(now(), 400);
    assert_eq!(cutoffs.period_ended_before("month"), days_ago(400));
    assert!(!expired(&closed("month", 401, 200), &cutoffs));
    assert!(expired(&closed("month", 401, 401), &cutoffs));
}

/// `quarter` is the analytics agent's alone: no scan continues it, so the
/// window decides.
#[test]
fn a_grain_no_scan_runs_at_takes_the_window() {
    assert_eq!(continuation_horizon_days("quarter"), None);
    assert!(expires(&closed("quarter", 91, 91)));
    assert!(!expires(&closed("quarter", 91, 89)));
}

/// Data a scan would never write (two grains under one event) is decided by
/// the longest horizon among them.
#[test]
fn mixed_grains_take_the_longest_horizon() {
    let mut event = closed("day", 120, 100);
    event.granularities.push("month".into());
    assert!(!expires(&event));
}

/// The rule the horizon exists for, checked by calendar rather than by the
/// constants it is built from: for every day of two years and every grain a
/// scan runs at, no event the sweep would delete can be continued
/// (`persist::resolve_event_id`: a bucket starting within
/// `CONTINUATION_GAP_BUCKETS` buckets of the event's newest) by a complete
/// bucket the ledger would announce (`period_end` within
/// `PERIOD_WINDOW_DAYS`).
#[test]
fn no_bucket_the_ledger_would_announce_can_continue_an_expired_event() {
    let gap = CONTINUATION_GAP_BUCKETS as u32;
    let mut day = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    while day < NaiveDate::from_ymd_opt(2028, 1, 1).unwrap() {
        let now = day.and_hms_opt(12, 0, 0).unwrap().and_utc();
        let cutoffs = Cutoffs::at(now, WINDOW);
        let announced_after = now - Duration::days(PERIOD_WINDOW_DAYS);
        for granularity in ["day", "week", "month"] {
            for bucket in buckets(granularity, now - Duration::days(400), now) {
                let end = advance(granularity, bucket, 1);
                if end < announced_after || end > now {
                    continue;
                }
                // The oldest bucket this one continues, and when it ended.
                let continued = retreat(granularity, bucket, gap);
                let event = EventSummary {
                    has_new: false,
                    last_touched: now - Duration::days(10_000),
                    newest_period_end: advance(granularity, continued, 1),
                    granularities: vec![granularity.to_string()],
                };
                assert!(
                    !expired(&event, &cutoffs),
                    "on {now} a {granularity} bucket starting {bucket} would be announced \
                     and continue an event that ended {}, which the sweep deletes",
                    event.newest_period_end
                );
            }
        }
        day = day.succ_opt().unwrap();
    }
}

/// The starts of the `granularity` buckets (UTC, weeks from Monday) from
/// `from` to `to`.
fn buckets(granularity: &str, from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<DateTime<Utc>> {
    let mut d = from.date_naive();
    match granularity {
        "week" => {
            while d.weekday().num_days_from_monday() != 0 {
                d = d.succ_opt().unwrap();
            }
        }
        "month" => d = d.with_day(1).unwrap(),
        _ => {}
    }
    let mut at = d.and_hms_opt(0, 0, 0).unwrap().and_utc();
    let mut out = Vec::new();
    while at <= to {
        out.push(at);
        at = advance(granularity, at, 1);
    }
    out
}

fn advance(granularity: &str, at: DateTime<Utc>, n: u32) -> DateTime<Utc> {
    match granularity {
        "day" => at + Duration::days(i64::from(n)),
        "week" => at + Duration::weeks(i64::from(n)),
        _ => at.checked_add_months(Months::new(n)).unwrap(),
    }
}

fn retreat(granularity: &str, at: DateTime<Utc>, n: u32) -> DateTime<Utc> {
    match granularity {
        "day" => at - Duration::days(i64::from(n)),
        "week" => at - Duration::weeks(i64::from(n)),
        _ => at.checked_sub_months(Months::new(n)).unwrap(),
    }
}

fn row(event_id: Option<Uuid>, workspace_id: Uuid) -> Candidate {
    Candidate {
        id: Uuid::new_v4(),
        workspace_id,
        event_id,
        granularity: "day".into(),
        period_end: days_ago(100).fixed_offset(),
        updated_at: days_ago(95).fixed_offset(),
    }
}

/// A scan's buckets are read as one event, whole; a row with no event is an
/// event of one, decided from the row itself.
#[test]
fn a_batch_reads_grouped_rows_as_one_event_and_lone_rows_as_their_own() {
    let ws = Uuid::new_v4();
    let event = Uuid::new_v4();
    let lone = row(None, ws);
    let batch = Batch::of(&[row(Some(event), ws), row(Some(event), ws), lone.clone()]);
    assert_eq!(batch.grouped.into_iter().collect::<Vec<_>>(), [(ws, event)]);
    assert_eq!(
        batch.lone.into_iter().collect::<Vec<_>>(),
        [(EventKey::Lone(lone.id), closed("day", 95, 100))]
    );
}

#[test]
fn split_separates_the_expired_from_the_kept() {
    let ws = Uuid::new_v4();
    let (old, live) = (Uuid::new_v4(), Uuid::new_v4());
    let mut events = BTreeMap::new();
    events.insert(EventKey::Event(ws, old), closed("day", 95, 100));
    let mut open = closed("day", 95, 100);
    open.has_new = true;
    events.insert(EventKey::Event(ws, live), open);
    let (doomed, kept) = split(events, &Cutoffs::at(now(), WINDOW));
    assert_eq!(doomed, [EventKey::Event(ws, old)]);
    assert_eq!(kept, [EventKey::Event(ws, live)]);
}

#[tokio::test]
async fn a_zero_window_is_refused_before_anything_is_read() {
    // Disconnected: a read would fail with a different error.
    let db = sea_orm::DatabaseConnection::default();
    let err = sweep_once(&db, now(), 0).await.unwrap_err();
    assert!(err.to_string().contains("0-day window"), "{err}");
}
