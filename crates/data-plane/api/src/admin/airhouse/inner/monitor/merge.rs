//! Putting what several pods reported into one answer. Pure: no reads here.
//!
//! The rule for a number depends on what it is. Counts add. A percentile does
//! not add, so a merged one is the worst pod's. A "highest in the minute" value
//! adds for concurrent work (active queries) and takes the highest for a wait.

use std::collections::BTreeMap;

use ::airhouse::stats::v1::{PodBody, PodTenant, Series, StatementStat};
use chrono::{DateTime, SecondsFormat, Timelike, Utc};
use serde::Serialize;

/// What the pods did in their last few minutes, merged.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub(super) struct Traffic {
    pub window_minutes: u64,
    pub pods: usize,
    pub pods_unreachable: usize,
    pub queries_per_min: Option<f64>,
    pub failed_ratio: Option<f64>,
    pub p95_ms: Option<u64>,
    pub queries_active: u64,
    pub queries_queued: u64,
    pub max_concurrent: Option<u64>,
    pub connections_active: u64,
    pub connections_max: Option<u64>,
    pub write_locks_held: u64,
    pub writes_waiting: u64,
    pub long_lock_waits: Option<u64>,
    /// Queries in the window, for the error-rate finding. Not part of the page's answer.
    #[serde(skip)]
    pub window_queries: u64,
    /// Failed and timed-out queries in the window, likewise.
    #[serde(skip)]
    pub window_bad: u64,
}

/// `None` when no pod answered: nothing was measured.
pub(super) fn traffic(pods: &[&PodBody], total_pods: usize, unreachable: usize) -> Option<Traffic> {
    if pods.is_empty() {
        return None;
    }
    let sum = |f: fn(&PodBody) -> u64| pods.iter().map(|p| f(p)).sum::<u64>();
    let minutes = pods.iter().map(|p| p.window.minutes).max().unwrap_or(0);
    let queries = sum(|p| p.window.queries);
    let bad = sum(|p| p.window.failed + p.window.timed_out);
    Some(Traffic {
        window_minutes: minutes,
        pods: total_pods,
        pods_unreachable: unreachable,
        queries_per_min: (minutes > 0).then(|| queries as f64 / minutes as f64),
        failed_ratio: (queries > 0).then(|| bad as f64 / queries as f64),
        p95_ms: pods
            .iter()
            .filter_map(|p| p.window.latency_ms.as_ref().map(|l| l.p95))
            .max(),
        queries_active: sum(|p| p.queries.active),
        queries_queued: sum(|p| p.queries.queued),
        max_concurrent: sum_all(pods.iter().map(|p| p.queries.max_concurrent)),
        connections_active: sum(|p| p.connections.active),
        connections_max: sum_all(pods.iter().map(|p| p.connections.max)),
        write_locks_held: sum(|p| p.write_lock.held),
        writes_waiting: sum(|p| p.write_lock.waiting),
        long_lock_waits: sum_some(pods.iter().map(|p| p.write_lock.waits_over_60s)),
        window_queries: queries,
        window_bad: bad,
    })
}

/// The sum, or `None` when any pod has no value: a limit one pod lacks is not
/// a limit for the group.
fn sum_all(values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.sum::<Option<u64>>()
}

/// The sum of the values that exist, `None` when none does.
fn sum_some(values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.fold(None, |acc, v| match (acc, v) {
        (None, v) => v,
        (acc, None) => acc,
        (Some(a), Some(b)) => Some(a + b),
    })
}

fn worst(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    a.max(b)
}

/// One minute of the merged series.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct MinutePoint {
    pub t: String,
    pub queries: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
    pub p50_ms: Option<u64>,
    pub p95_ms: Option<u64>,
    pub active_max: u64,
    pub write_lock_wait_max_ms: Option<u64>,
}

/// The minute a point is for, as one text every pod agrees on. A time that
/// does not parse is kept as it is, so it lines up with itself only.
fn minute_key(t: &str) -> String {
    match DateTime::parse_from_rfc3339(t) {
        Ok(at) => at
            .with_timezone(&Utc)
            .with_second(0)
            .and_then(|at| at.with_nanosecond(0))
            .map_or_else(
                || t.to_string(),
                |at| at.to_rfc3339_opts(SecondsFormat::Secs, true),
            ),
        Err(_) => t.to_string(),
    }
}

/// Series aligned on the minute, oldest first. A minute some pods lack is
/// summed over the pods that have it.
pub(super) fn merge_series(pods: &[&Series]) -> Vec<MinutePoint> {
    let mut by_minute: BTreeMap<String, MinutePoint> = BTreeMap::new();
    for point in pods.iter().flat_map(|s| &s.points) {
        let t = minute_key(&point.t);
        let merged = by_minute.entry(t.clone()).or_insert_with(|| MinutePoint {
            t,
            queries: 0,
            failed: 0,
            timed_out: 0,
            rejected: 0,
            p50_ms: None,
            p95_ms: None,
            active_max: 0,
            write_lock_wait_max_ms: None,
        });
        merged.queries += point.queries;
        merged.failed += point.failed;
        merged.timed_out += point.timed_out;
        merged.rejected += point.rejected;
        merged.p50_ms = worst(merged.p50_ms, point.p50_ms);
        merged.p95_ms = worst(merged.p95_ms, point.p95_ms);
        merged.active_max += point.active_max;
        merged.write_lock_wait_max_ms =
            worst(merged.write_lock_wait_max_ms, point.write_lock_wait_max_ms);
    }
    by_minute.into_values().collect()
}

/// Statement statistics merged by (tenant, fingerprint), the costliest first.
pub(super) fn merge_statements(rows: Vec<StatementStat>, limit: usize) -> Vec<StatementStat> {
    let mut merged: BTreeMap<(String, String), StatementStat> = BTreeMap::new();
    for row in rows {
        match merged.entry((row.tenant.clone(), row.fingerprint.clone())) {
            std::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(row);
            }
            std::collections::btree_map::Entry::Occupied(mut slot) => {
                add_statement(slot.get_mut(), row)
            }
        }
    }
    let mut out: Vec<StatementStat> = merged.into_values().collect();
    for row in &mut out {
        row.mean_ms = if row.calls > 0 {
            row.total_ms / row.calls as f64
        } else {
            0.0
        };
    }
    out.sort_by(|a, b| {
        b.total_ms
            .total_cmp(&a.total_ms)
            .then_with(|| (&a.tenant, &a.fingerprint).cmp(&(&b.tenant, &b.fingerprint)))
    });
    out.truncate(limit);
    out
}

fn add_statement(into: &mut StatementStat, row: StatementStat) {
    into.calls += row.calls;
    into.errors += row.errors;
    into.total_ms += row.total_ms;
    into.rows += row.rows;
    into.max_ms = into.max_ms.max(row.max_ms);
    // RFC 3339 in UTC, as Airhouse writes it, orders as text.
    if row.first_seen < into.first_seen {
        into.first_seen = row.first_seen;
    }
    if row.last_seen > into.last_seen {
        into.last_seen = row.last_seen;
    }
}

/// One tenant's last hour on the pods, merged.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct TenantTraffic {
    pub queries_1h: u64,
    pub failed_1h: u64,
    pub timed_out_1h: u64,
    pub rejected_1h: u64,
    pub p95_ms: Option<u64>,
    pub active_queries: u64,
    pub sessions: Option<u64>,
    pub write_lock_held_ms: Option<u64>,
    pub writes_waiting: u64,
    pub long_lock_waits: u64,
}

/// Per tenant: counts add, `p95_ms` and `write_lock_held_ms` are the highest
/// of any pod. A tenant no pod has served is absent.
pub(super) fn merge_pod_tenants(pods: &[&[PodTenant]]) -> BTreeMap<String, TenantTraffic> {
    let mut out: BTreeMap<String, TenantTraffic> = BTreeMap::new();
    for t in pods.iter().flat_map(|p| p.iter()) {
        let row = out.entry(t.tenant.clone()).or_insert(TenantTraffic {
            queries_1h: 0,
            failed_1h: 0,
            timed_out_1h: 0,
            rejected_1h: 0,
            p95_ms: None,
            active_queries: 0,
            sessions: None,
            write_lock_held_ms: None,
            writes_waiting: 0,
            long_lock_waits: 0,
        });
        row.queries_1h += t.last_hour.queries;
        row.failed_1h += t.last_hour.failed;
        row.timed_out_1h += t.last_hour.timed_out;
        row.rejected_1h += t.last_hour.rejected;
        row.p95_ms = worst(row.p95_ms, t.last_hour.latency_ms.as_ref().map(|l| l.p95));
        row.active_queries += t.active_queries;
        row.sessions = sum_some([row.sessions, t.sessions].into_iter());
        row.write_lock_held_ms = worst(row.write_lock_held_ms, t.write_lock.held_ms);
        row.writes_waiting += t.write_lock.waiting;
        row.long_lock_waits += t.write_lock.waits_over_60s;
    }
    out
}
