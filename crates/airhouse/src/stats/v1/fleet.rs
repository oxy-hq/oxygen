//! Control-plane responses of the versioned monitoring API (`/api/v1/...`).
//!
//! A number Airhouse could not measure is `null` there, so it is an `Option`
//! here. No struct denies unknown fields: a newer Airhouse may add some.
//! Serializing is for passing a part of an answer on to the admin page as it is.

use serde::{Deserialize, Serialize};

/// `GET /api/v1`: the paths this process serves.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct IndexBody {
    pub endpoints: Vec<String>,
}

/// One entry of the `sources` object. `state` is `ok`, `unavailable` or
/// (for `history`) `disabled`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UpstreamSource {
    pub state: String,
    pub reason: Option<String>,
    pub age_secs: Option<i64>,
}

/// A source the response did not mention is `None`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct UpstreamSources {
    pub health: Option<UpstreamSource>,
    pub usage: Option<UpstreamSource>,
    pub runs: Option<UpstreamSource>,
    pub events: Option<UpstreamSource>,
    pub history: Option<UpstreamSource>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub tables: i64,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetTenants {
    pub total: i64,
    /// `None` when neither the health nor the usage scan answered.
    pub scanned: Option<i64>,
    pub unreadable: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetCompaction {
    pub backlog_files: Option<i64>,
    pub backlog_bytes: Option<i64>,
    pub unplannable_small_files: Option<i64>,
    pub stalled_tenants: Option<i64>,
    pub unmergeable_file_sets: Option<i64>,
}

/// `GET /api/v1/fleet`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct FleetBody {
    pub sources: UpstreamSources,
    pub tenants: FleetTenants,
    pub tier: Option<String>,
    pub storage: Option<Storage>,
    pub writes_24h: Option<i64>,
    pub compaction: Option<FleetCompaction>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TenantCompaction {
    pub backlog_files: i64,
    pub backlog_bytes: i64,
    pub small_files: i64,
    pub unplannable_small_files: i64,
    pub snapshot_depth: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TenantMaintenance {
    pub last_run_at: String,
    pub last_stop_reason: String,
    pub last_duration_ms: i64,
    pub last_merged_at: Option<String>,
    pub runs_without_merge: i64,
    pub runs_seen: i64,
    pub stalled: bool,
}

/// One tenant of `GET /api/v1/tenants`, and the head of a tenant's own page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Tenant {
    pub tenant: String,
    pub status: Option<String>,
    pub created_at: Option<String>,
    pub tier: Option<String>,
    pub reasons: Vec<String>,
    pub health_error: Option<String>,
    pub usage_error: Option<String>,
    pub storage: Option<Storage>,
    pub writes_24h: Option<i64>,
    pub tables_upserting: Option<i64>,
    pub last_write_at: Option<String>,
    pub compaction: Option<TenantCompaction>,
    pub maintenance: Option<TenantMaintenance>,
}

/// `GET /api/v1/tenants`, worst first.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantsBody {
    pub sources: UpstreamSources,
    pub tenants: Vec<Tenant>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SchemaUsage {
    pub schema: String,
    pub tables: i64,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub writes_24h: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TableUsage {
    pub table_id: i64,
    pub schema: String,
    pub table: String,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub avg_file_bytes: i64,
    pub writes_24h: i64,
    pub delete_files: i64,
    pub upserting: bool,
    pub last_write_at: Option<String>,
    pub tier: Option<String>,
    pub reasons: Vec<String>,
    pub small_files: Option<i64>,
    pub backlog_files: Option<i64>,
}

/// One maintenance run. `tenant` is set on the fleet-wide list only; it is
/// not passed on, the page's row carries `tenant_id` instead.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    #[serde(skip_serializing)]
    pub tenant: Option<String>,
    pub started_at: String,
    pub duration_ms: i64,
    pub units_planned: i64,
    pub units_committed: i64,
    pub units_conflicted: i64,
    pub units_failed: i64,
    pub files_eliminated: i64,
    pub backlog_files_before: i64,
    pub backlog_files_after: i64,
    pub snapshots_expired: i64,
    pub objects_deleted: i64,
    pub bytes_reclaimed: i64,
    pub delete_failures: i64,
    pub stop_reason: String,
    pub dry_run: bool,
}

/// A file set the compactor refuses to merge. `tenant` as on [`Run`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    #[serde(skip_serializing)]
    pub tenant: Option<String>,
    pub table_id: i64,
    pub detail: String,
    pub files: i64,
    pub first_seen: String,
    pub last_seen: String,
    pub seen_count: i64,
}

/// `GET /api/v1/tenants/{id}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantBody {
    pub sources: UpstreamSources,
    pub tenant: Tenant,
    /// Each list is `None` when Airhouse could not read it: `schemas` and
    /// `tables` when this tenant's usage scan failed, `runs` and `events`
    /// when the control-plane database read failed.
    pub schemas: Option<Vec<SchemaUsage>>,
    pub tables: Option<Vec<TableUsage>>,
    pub runs: Option<Vec<Run>>,
    pub events: Option<Vec<Event>>,
}

/// `GET /api/v1/maintenance/runs`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RunsBody {
    pub runs: Vec<Run>,
}

/// `GET /api/v1/maintenance/events`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct EventsBody {
    pub events: Vec<Event>,
}

/// One point of `GET /api/v1/fleet/history` or `/tenants/{id}/history`.
/// `tenants` is on the fleet series only.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HistoryPoint {
    pub t: String,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub tables: i64,
    pub backlog_files: Option<i64>,
    pub writes_24h: Option<i64>,
    pub tenants: Option<i64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HistoryBody {
    pub interval_secs: Option<i64>,
    pub points: Vec<HistoryPoint>,
}
