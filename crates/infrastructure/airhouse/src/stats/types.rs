//! The JSON Airhouse answers on its stats endpoints, as much of it as Oxy reads.
//!
//! Every struct is `#[serde(default)]`: these endpoints are not versioned, the
//! deployed image moves on its own train, and a field Airhouse has not added
//! yet (or has dropped) must read as absent, not fail the whole page.

use serde::Deserialize;

/// `GET /api/maintenance`: every tenant's file fragmentation, scored.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MaintenanceReport {
    /// When Airhouse built the report (it caches it), seconds since the epoch.
    pub generated_at_unix: u64,
    pub tenants_total: u64,
    pub tenants_failed: u64,
    /// `healthy`, `warning` or `critical`.
    pub tier: String,
    /// At least one tenant could not be read, so the totals cover part of the fleet.
    pub totals_partial: bool,
    pub tenants: Vec<TenantReport>,
}

/// One tenant in the maintenance report. Exactly one of `health` and `error` is set.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantReport {
    pub tenant: String,
    pub health: Option<TenantHealth>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantHealth {
    pub live_files: u64,
    pub small_files: u64,
    /// Files the compactor has planned to merge and has not merged yet.
    pub backlog_files: u64,
    /// Small files the compactor cannot plan a merge for.
    pub unplannable_small_files: u64,
    pub snapshot_depth: Option<i64>,
    pub reasons: Vec<String>,
    pub tier: String,
    /// The same scoring per table. Airhouse puts most reasons here and leaves
    /// the tenant's own list empty.
    pub tables: Vec<TableHealth>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TableHealth {
    pub table_id: i64,
    pub reasons: Vec<String>,
    pub tier: String,
}

impl TenantHealth {
    /// The tenant's reasons, then each distinct table reason with how many
    /// tables it applies to.
    pub fn all_reasons(&self) -> Vec<String> {
        let mut by_reason: Vec<(&str, usize)> = Vec::new();
        for reason in self.tables.iter().flat_map(|t| &t.reasons) {
            match by_reason.iter_mut().find(|(r, _)| r == reason) {
                Some((_, tables)) => *tables += 1,
                None => by_reason.push((reason, 1)),
            }
        }
        let tables = by_reason.into_iter().map(|(reason, n)| match n {
            1 => format!("{reason} (1 table)"),
            n => format!("{reason} ({n} tables)"),
        });
        self.reasons.iter().cloned().chain(tables).collect()
    }
}

/// `GET /api/usage`: what each tenant stores and how often it is written.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UsageReport {
    pub tenants: Vec<TenantUsage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantUsage {
    pub tenant: String,
    /// Set when this tenant's catalog could not be read; the counts are then absent.
    pub error: Option<String>,
    pub tables_total: u64,
    pub live_files: i64,
    pub rows: i64,
    pub bytes: i64,
    /// Commits that wrote data files in the last 24 hours.
    pub writes_24h: i64,
    /// Tables whose writers update or delete rows, not only append.
    pub tables_upserting: u64,
    pub tables: Vec<TableUsage>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TableUsage {
    pub table_name: String,
    pub schema_name: String,
    pub live_files: i64,
    pub rows: i64,
    pub bytes: i64,
    pub snapshots_24h: i64,
    pub delete_files: i64,
    pub last_write_unix: Option<i64>,
}

/// `GET /api/maintenance/history`: one row per tenant per maintenance run.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MaintenanceHistory {
    pub runs: Vec<MaintenanceRun>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MaintenanceRun {
    pub tenant: String,
    /// RFC 3339.
    pub started_at: String,
    pub duration_ms: i64,
    pub units_planned: i64,
    pub units_committed: i64,
    pub units_failed: i64,
    /// Files this run merged away. Zero run after run is a compactor that is not working.
    pub files_eliminated: i64,
    pub backlog_files_before: i64,
    pub backlog_files_after: i64,
    pub bytes_reclaimed: i64,
    /// Why the run stopped, in Airhouse's words (`Drained`, `Stalled`, `BudgetExhausted`, ...).
    pub stop_reason: String,
    pub dry_run: bool,
}

/// `GET /api/compaction/events`: file sets the compactor refuses to merge.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CompactionEvents {
    pub events: Vec<CompactionEvent>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CompactionEvent {
    pub tenant: String,
    pub table_id: i64,
    pub detail: String,
    pub file_ids: Vec<i64>,
    /// RFC 3339.
    pub first_seen: String,
    /// RFC 3339.
    pub last_seen: String,
    pub seen_count: i64,
}

/// `GET /api/stats` on one process: its counters since it started.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProcessStats {
    pub version: String,
    pub uptime_secs: u64,
    pub queries_total: u64,
    pub queries_active: u64,
    pub queries_failed: u64,
    pub queries_timed_out: u64,
    pub queries_rejected: u64,
    pub connections_active: u64,
    pub connections_rejected: u64,
    pub cache_hit_ratio: f64,
    /// `closed`, `open` or `half-open`, in Airhouse's spelling.
    pub circuit_breaker_state: String,
    pub circuit_breaker_trips: u64,
    pub max_concurrent_queries: u64,
}
