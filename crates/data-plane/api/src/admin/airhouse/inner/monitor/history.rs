//! The storage history the pages draw: the fleet's, a tenant's, or the sum of
//! a bounded operator's tenants.

use std::collections::BTreeMap;

use ::airhouse::stats::v1::{HistoryBody, HistoryPoint};
use serde::Serialize;

/// A bounded operator's fleet history is a sum of one read per tenant; past
/// this many tenants that is too many reads for a page load.
pub(super) const MAX_SUMMED_TENANTS: usize = 25;
/// Days of history every page asks for.
pub(super) const HISTORY_DAYS: u32 = 30;
pub(super) const TOO_MANY_TENANTS: &str = "too many tenants to sum";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct FleetPoint {
    pub t: String,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub backlog_files: Option<i64>,
    pub tenants: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct TenantPoint {
    pub t: String,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub backlog_files: Option<i64>,
    pub writes_24h: Option<i64>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct History<P> {
    pub interval_secs: i64,
    pub points: Vec<P>,
}

const DAY_SECS: i64 = 86_400;

/// The fleet's own series as Airhouse gave it.
pub(super) fn fleet_history(body: &HistoryBody) -> History<FleetPoint> {
    History {
        interval_secs: body.interval_secs.unwrap_or(DAY_SECS),
        points: body
            .points
            .iter()
            .map(|p| FleetPoint {
                t: p.t.clone(),
                bytes: p.bytes,
                rows: p.rows,
                live_files: p.live_files,
                backlog_files: p.backlog_files,
                tenants: p.tenants.unwrap_or(1),
            })
            .collect(),
    }
}

pub(super) fn tenant_history(body: &HistoryBody) -> History<TenantPoint> {
    History {
        interval_secs: body.interval_secs.unwrap_or(DAY_SECS),
        points: body
            .points
            .iter()
            .map(|p| TenantPoint {
                t: p.t.clone(),
                bytes: p.bytes,
                rows: p.rows,
                live_files: p.live_files,
                backlog_files: p.backlog_files,
                writes_24h: p.writes_24h,
            })
            .collect(),
    }
}

/// Several tenants' series added up, point by point on `t`. `backlog_files`
/// is a sum of the tenants that know it, `None` where none does. `tenants` is
/// how many series have the point.
pub(super) fn sum_histories(series: &[&HistoryBody]) -> History<FleetPoint> {
    let mut by_time: BTreeMap<&str, FleetPoint> = BTreeMap::new();
    for p in series.iter().flat_map(|s| &s.points) {
        add_point(by_time.entry(&p.t).or_insert_with(|| empty_point(&p.t)), p);
    }
    History {
        interval_secs: series
            .iter()
            .find_map(|s| s.interval_secs)
            .unwrap_or(DAY_SECS),
        points: by_time.into_values().collect(),
    }
}

fn empty_point(t: &str) -> FleetPoint {
    FleetPoint {
        t: t.to_string(),
        bytes: 0,
        rows: 0,
        live_files: 0,
        backlog_files: None,
        tenants: 0,
    }
}

fn add_point(into: &mut FleetPoint, p: &HistoryPoint) {
    into.bytes += p.bytes;
    into.rows += p.rows;
    into.live_files += p.live_files;
    into.backlog_files = match (into.backlog_files, p.backlog_files) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => Some(a + b),
    };
    into.tenants += 1;
}
