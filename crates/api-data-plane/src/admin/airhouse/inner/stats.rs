//! `GET /admin/airhouse/stats`: what Airhouse reports about itself, per tenant
//! and per data-plane pod, joined to the workspace each tenant belongs to.
//!
//! [`super::list_fleet`] answers from Oxy's own database: which workspace has a
//! tenant. This asks Airhouse: how much each tenant stores, whether its files
//! are being compacted, who is writing, and whether the data planes are
//! refusing or queueing work. Those are the numbers that moved before the
//! incidents of 2026-10-22 to 2026-12-03 and were readable only in Grafana or
//! in a drain Job's logs.
//!
//! Nothing here is stored and nothing has a history: each request reads
//! Airhouse live (it caches its own reports), and the per-pod counters count
//! from the pod's start. Trends and every alert stay in Grafana.
//!
//! **A source that did not answer is said so, never drawn as zero.** Each of
//! the five reads fails on its own ([`Sources`]), and the values it would have
//! filled are `None`.

mod assemble;
mod collect;
mod compaction;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use axum::extract::Json;
use axum::http::StatusCode;
use oxy_platform::db::establish_connection;
use sea_orm::{ColumnTrait, DatabaseConnection, DbErr, EntityTrait, QueryFilter, QuerySelect};
use serde::Serialize;
use tracing::{error, instrument};
use uuid::Uuid;

use ::airhouse::entity::tenants::Entity as AirhouseTenants;

pub use compaction::Compaction;

/// Ceiling on the tenant rows read to name each tenant's workspace. The same
/// order of magnitude as the fleet page's cap; past it a tenant is shown
/// without a workspace name rather than dropped.
const MAX_OWNER_ROWS: u64 = 2000;

/// Whether one upstream read answered.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Source {
    /// `ok`, `unavailable`, `not_configured`, `unsupported` (this Airhouse
    /// predates the monitoring API) or `pending` (this answer did not ask it;
    /// the full answer does).
    pub state: &'static str,
    /// Why not, in the upstream's own words when it gave any.
    pub reason: Option<String>,
    /// How old what the source answered is, in seconds. Set only for an `ok`
    /// source whose upstream gave an age the page shows: Airhouse's health
    /// report, which it serves from an earlier scan while it scans again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_secs: Option<i64>,
}

impl Source {
    pub(super) fn ok() -> Self {
        Self {
            state: "ok",
            reason: None,
            age_secs: None,
        }
    }
    pub(super) fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            state: "unavailable",
            reason: Some(reason.into()),
            age_secs: None,
        }
    }
    pub(super) fn not_configured(reason: impl Into<String>) -> Self {
        Self {
            state: "not_configured",
            reason: Some(reason.into()),
            age_secs: None,
        }
    }
    pub(super) fn unsupported(reason: impl Into<String>) -> Self {
        Self {
            state: "unsupported",
            reason: Some(reason.into()),
            age_secs: None,
        }
    }
    /// Not asked in this answer, which a page reads first because it is quick.
    pub(super) fn pending() -> Self {
        Self {
            state: "pending",
            reason: None,
            age_secs: None,
        }
    }
    /// With the age the upstream gave for what it answered.
    pub(super) fn aged(mut self, age_secs: Option<i64>) -> Self {
        self.age_secs = age_secs;
        self
    }
    pub(super) fn of<T>(read: &Result<T, String>) -> Self {
        match read {
            Ok(_) => Self::ok(),
            Err(e) => Self::unavailable(e.clone()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Sources {
    /// File health per tenant (`/api/maintenance`).
    pub health: Source,
    /// Storage and write counts per tenant (`/api/usage`).
    pub usage: Source,
    /// Maintenance runs (`/api/maintenance/history`).
    pub runs: Source,
    /// File sets the compactor refuses to merge (`/api/compaction/events`).
    pub events: Source,
    /// The data-plane pods (`AIRHOUSE_DP_STATS_HOSTS`).
    pub data_planes: Source,
}

/// Totals over the tenants the caller may see. `None` where the source that
/// would have filled it did not answer.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Fleet {
    pub tenants: usize,
    /// Tenants whose catalog Airhouse could not read. Their numbers are missing
    /// from every total here.
    pub unread: usize,
    /// Tenants whose compaction has stopped merging files. `None` when the
    /// maintenance history was not read: then nobody checked, and that is not
    /// "none stalled".
    pub stalled: Option<usize>,
    /// The worst health among the tenants: `healthy`, `warning`, `critical`.
    pub tier: Option<String>,
    pub bytes: Option<i64>,
    pub rows: Option<i64>,
    pub writes_24h: Option<i64>,
    pub live_files: Option<u64>,
    pub backlog_files: Option<u64>,
    /// How old Airhouse's health report is, in seconds.
    pub health_age_secs: Option<i64>,
    /// Writes that waited over a minute for their tenant's write lock, summed
    /// over the pods, since each pod started.
    pub long_write_lock_waits: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantHealthStats {
    pub tier: String,
    pub reasons: Vec<String>,
    pub live_files: u64,
    pub small_files: u64,
    pub backlog_files: u64,
    pub unplannable_small_files: u64,
    pub snapshot_depth: Option<i64>,
}

/// A schema's share of a tenant: who is writing, and how much.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SchemaUsage {
    pub schema: String,
    pub tables: usize,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub writes_24h: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TableUsageRow {
    pub schema: String,
    pub table: String,
    pub bytes: i64,
    pub rows: i64,
    pub live_files: i64,
    pub writes_24h: i64,
    /// The table's writers update or delete rows, so its files carry deletes.
    pub upserting: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantUsageStats {
    pub tables: u64,
    pub live_files: i64,
    pub rows: i64,
    pub bytes: i64,
    pub writes_24h: i64,
    pub tables_upserting: u64,
    /// RFC 3339. `None` when no table has been written.
    pub last_write_at: Option<String>,
    /// Busiest first, at most [`assemble::MAX_SCHEMAS`].
    pub schemas: Vec<SchemaUsage>,
    /// Busiest first, at most [`assemble::MAX_TABLES`].
    pub top_tables: Vec<TableUsageRow>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TenantQueries {
    pub total: u64,
    pub rejected: u64,
}

/// One Airhouse tenant.
#[derive(Debug, Clone, Serialize)]
pub struct TenantStats {
    pub tenant_id: String,
    pub workspace_id: Option<Uuid>,
    pub workspace_name: Option<String>,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
    /// False when Oxy has a tenant row and neither Airhouse report lists it.
    pub known_to_airhouse: bool,
    pub health: Option<TenantHealthStats>,
    /// Why Airhouse could not score this tenant's files.
    pub health_error: Option<String>,
    pub usage: Option<TenantUsageStats>,
    pub usage_error: Option<String>,
    pub compaction: Option<Compaction>,
    /// Queries since the data-plane pods started, summed over the pods.
    pub queries: Option<TenantQueries>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PodCounters {
    pub version: String,
    pub uptime_secs: u64,
    pub queries_active: u64,
    pub queries_total: u64,
    pub queries_failed: u64,
    pub queries_timed_out: u64,
    pub queries_rejected: u64,
    pub max_concurrent_queries: u64,
    pub connections_active: u64,
    pub connections_rejected: u64,
    pub connections_queued: Option<u64>,
    pub tenant_connection_refusals: Option<u64>,
    pub cache_hit_ratio: f64,
    pub circuit_breaker_state: String,
    pub circuit_breaker_trips: u64,
    pub instances_resident: Option<u64>,
    pub max_instances: Option<u64>,
    pub instance_evictions: Option<u64>,
    pub write_lock_waits: Option<u64>,
    pub long_write_lock_waits: Option<u64>,
    pub write_lock_holds: Option<u64>,
    pub long_write_lock_holds: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PodStats {
    pub address: String,
    /// Why this pod did not answer. `counters` is then `None`.
    pub error: Option<String>,
    pub counters: Option<PodCounters>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoolStats {
    pub name: String,
    pub host: String,
    /// Why the pool's pods could not be found.
    pub error: Option<String>,
    pub pods: Vec<PodStats>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunRow {
    pub tenant_id: String,
    pub workspace_name: Option<String>,
    pub started_at: String,
    pub duration_ms: i64,
    pub units_planned: i64,
    pub units_committed: i64,
    pub units_failed: i64,
    pub files_eliminated: i64,
    pub backlog_files_before: i64,
    pub backlog_files_after: i64,
    pub bytes_reclaimed: i64,
    pub stop_reason: String,
    pub dry_run: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventRow {
    pub tenant_id: String,
    pub workspace_name: Option<String>,
    pub table_id: i64,
    pub detail: String,
    pub files: usize,
    pub first_seen: String,
    pub last_seen: String,
    pub seen_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AirhouseStats {
    /// RFC 3339.
    pub generated_at: String,
    /// False when the deployment has no Airhouse. Everything else is then empty.
    pub configured: bool,
    /// The control plane's version. `None` when it did not answer.
    pub version: Option<String>,
    pub sources: Sources,
    pub fleet: Fleet,
    /// Worst first.
    pub tenants: Vec<TenantStats>,
    pub data_planes: Vec<PoolStats>,
    /// Newest first, at most [`assemble::MAX_RUNS`].
    pub runs: Vec<RunRow>,
    pub events: Vec<EventRow>,
}

/// The workspace and org a tenant belongs to, from Oxy's database.
#[derive(Debug, Clone)]
pub(super) struct Owner {
    pub workspace_id: Uuid,
    pub workspace_name: String,
    pub org_id: Option<Uuid>,
    pub org_name: Option<String>,
}

/// `scope` is the orgs the caller may see, or `None` for unbounded. A bounded
/// caller gets its own orgs' tenants and totals over those; the pods are the
/// deployment's and carry no tenant's data, so they are shown to every caller
/// the capability admits.
#[instrument(skip(user, scope), fields(user_id = %user.id))]
pub async fn stats(
    user: &oxy_authz::AuthenticatedUser,
    scope: Option<&[Uuid]>,
) -> Result<Json<AirhouseStats>, StatusCode> {
    let now = chrono::Utc::now();
    let Some(config) = ::airhouse::config::AirhouseConfig::cached().as_runtime() else {
        return Ok(Json(assemble::not_configured(now)));
    };
    let db = establish_connection().await.map_err(|e| {
        error!("airhouse stats: connect: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let pools = ::airhouse::stats::data_planes::pools_from_env();
    let (readings, owners) = tokio::join!(collect::read(&config.base_url, pools), owners(&db));
    let owners = owners.map_err(|e| {
        error!("airhouse stats: load tenant owners: {e}");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    Ok(Json(assemble::assemble(readings, &owners, scope, now)))
}

/// Every Airhouse tenant Oxy has a row for, keyed by its Airhouse-side id.
/// Three queries joined in memory, as the fleet read does.
pub(super) async fn owners(db: &DatabaseConnection) -> Result<HashMap<String, Owner>, DbErr> {
    let tenants = AirhouseTenants::find()
        .limit(MAX_OWNER_ROWS)
        .all(db)
        .await?;
    let workspace_ids: Vec<Uuid> = tenants.iter().map(|t| t.workspace_id).collect();
    let workspaces: HashMap<Uuid, entity::workspaces::Model> = entity::prelude::Workspaces::find()
        .filter(entity::workspaces::Column::Id.is_in(workspace_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|w| (w.id, w))
        .collect();
    let org_ids: Vec<Uuid> = workspaces.values().filter_map(|w| w.org_id).collect();
    let orgs: HashMap<Uuid, String> = entity::prelude::Organizations::find()
        .filter(entity::organizations::Column::Id.is_in(org_ids))
        .all(db)
        .await?
        .into_iter()
        .map(|o| (o.id, o.name))
        .collect();
    Ok(tenants
        .into_iter()
        .filter_map(|t| {
            let ws = workspaces.get(&t.workspace_id)?;
            let owner = Owner {
                workspace_id: ws.id,
                workspace_name: ws.name.clone(),
                org_id: ws.org_id,
                org_name: ws.org_id.and_then(|id| orgs.get(&id).cloned()),
            };
            Some((t.airhouse_tenant_id, owner))
        })
        .collect())
}
