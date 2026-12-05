//! The overview's totals, over the tenants the caller may see.

use ::airhouse::stats::v1::{Tenant, UpstreamSources};
use serde::Serialize;

use super::common::upstream_source;

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct FleetTotals {
    pub(super) tenants: usize,
    /// Tenants Airhouse could not scan. Their numbers are missing from the totals.
    pub(super) unreadable: usize,
    pub(super) tier: Option<String>,
    pub(super) bytes: Option<i64>,
    pub(super) rows: Option<i64>,
    pub(super) live_files: Option<i64>,
    pub(super) tables: Option<i64>,
    pub(super) writes_24h: Option<i64>,
    pub(super) backlog_files: Option<i64>,
    pub(super) stalled_tenants: Option<usize>,
    pub(super) unmergeable_file_sets: Option<usize>,
}

pub(super) fn is_unreadable(t: &Tenant) -> bool {
    t.health_error.is_some() || t.usage_error.is_some()
}

/// Whether the source that fills a number answered: a number from a source
/// that did not is `None`, not a sum of what was left.
fn up(source: &Option<::airhouse::stats::v1::UpstreamSource>) -> bool {
    upstream_source(source.as_ref()).state != "unavailable"
}

/// `events` is how many unmergeable file sets the caller's tenants have, `None`
/// when that list was not read.
pub(super) fn totals(
    tenants: &[&Tenant],
    sources: &UpstreamSources,
    events: Option<usize>,
) -> FleetTotals {
    let usage = |f: fn(&Tenant) -> Option<i64>| {
        up(&sources.usage).then(|| tenants.iter().filter_map(|t| f(t)).sum())
    };
    let unreadable = tenants.iter().filter(|t| is_unreadable(t)).count();
    FleetTotals {
        tenants: tenants.len(),
        unreadable,
        tier: up(&sources.health).then(|| worst_tier(tenants, unreadable)),
        bytes: usage(|t| t.storage.as_ref().map(|s| s.bytes)),
        rows: usage(|t| t.storage.as_ref().map(|s| s.rows)),
        live_files: usage(|t| t.storage.as_ref().map(|s| s.live_files)),
        tables: usage(|t| t.storage.as_ref().map(|s| s.tables)),
        writes_24h: usage(|t| t.writes_24h),
        backlog_files: up(&sources.health).then(|| {
            tenants
                .iter()
                .filter_map(|t| t.compaction.as_ref())
                .map(|c| c.backlog_files)
                .sum()
        }),
        stalled_tenants: up(&sources.runs).then(|| {
            tenants
                .iter()
                .filter(|t| t.maintenance.as_ref().is_some_and(|m| m.stalled))
                .count()
        }),
        unmergeable_file_sets: events,
    }
}

/// The worst tier among the tenants. A tenant that could not be read floors it
/// at `warning`: an unknown is not healthy.
fn worst_tier(tenants: &[&Tenant], unreadable: usize) -> String {
    let rank = |tier: &str| match tier {
        "critical" => 2,
        "warning" => 1,
        _ => 0,
    };
    let mut worst = tenants
        .iter()
        .filter_map(|t| t.tier.as_deref())
        .map(rank)
        .max()
        .unwrap_or(0);
    if unreadable > 0 {
        worst = worst.max(1);
    }
    ["healthy", "warning", "critical"][worst].to_string()
}
