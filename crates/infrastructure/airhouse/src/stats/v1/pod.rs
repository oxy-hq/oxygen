//! Data-plane responses of the versioned monitoring API. Every number is for
//! the one pod that answered; a reader calls every pod.

use serde::{Deserialize, Serialize};

use super::figures::{CostFigures, lenient_percent};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CircuitBreaker {
    pub state: String,
    pub trips: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProcessInfo {
    pub started_at: Option<String>,
    pub uptime_secs: u64,
    pub ready: bool,
    pub draining: bool,
    pub circuit_breaker: CircuitBreaker,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueryCounters {
    pub active: u64,
    pub queued: u64,
    pub max_concurrent: Option<u64>,
    pub total: u64,
    pub succeeded: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ConnectionCounters {
    pub active: u64,
    pub queued: u64,
    /// The pod's connection limit. `None` when it has none.
    pub max: Option<u64>,
    pub total: u64,
    pub rejected: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExecutionCounters {
    pub threads: u64,
    pub in_flight: u64,
    pub queue_depth: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceCounters {
    pub resident: u64,
    pub live: u64,
    pub draining: u64,
    pub max: u64,
    pub builds: u64,
    pub build_failures: u64,
    pub evictions: u64,
    pub evictions_in_use: u64,
    pub worker_pool_exhausted: u64,
    pub spill_bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CacheCounters {
    pub hits: u64,
    pub misses: u64,
    pub hit_ratio: Option<f64>,
    pub memory_bytes: u64,
    pub rows: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WriteLockCounters {
    pub held: u64,
    pub waiting: u64,
    pub waits: u64,
    pub waits_over_60s: Option<u64>,
    pub holds: u64,
    pub holds_over_60s: Option<u64>,
    pub longest_current_hold_ms: Option<u64>,
    pub longest_current_wait_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Latency {
    pub p50: u64,
    pub p95: u64,
    pub p99: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub minutes: u64,
    pub queries: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
    pub latency_ms: Option<Latency>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SeriesPoint {
    pub t: String,
    pub queries: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
    pub p50_ms: Option<u64>,
    pub p95_ms: Option<u64>,
    pub p99_ms: Option<u64>,
    pub active_max: u64,
    pub connections_max: u64,
    pub queued_max: u64,
    pub write_lock_wait_max_ms: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    pub interval_secs: u64,
    /// Oldest first.
    pub points: Vec<SeriesPoint>,
}

/// `GET /api/v1/pod`, without the envelope.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PodBody {
    pub process: ProcessInfo,
    pub queries: QueryCounters,
    pub connections: ConnectionCounters,
    pub execution: ExecutionCounters,
    pub instances: InstanceCounters,
    pub cache: CacheCounters,
    pub write_lock: WriteLockCounters,
    pub window: Window,
    pub series: Series,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantLastHour {
    pub queries: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
    pub latency_ms: Option<Latency>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TenantWriteLock {
    pub held_ms: Option<u64>,
    pub waiting: u64,
    pub waits: u64,
    pub waits_over_60s: u64,
    pub max_wait_ms: Option<u64>,
}

/// One tenant of `GET /api/v1/pod/tenants`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PodTenant {
    pub tenant: String,
    pub queries: u64,
    pub failed: u64,
    pub timed_out: u64,
    pub rejected: u64,
    pub last_hour: TenantLastHour,
    pub active_queries: u64,
    pub sessions: Option<u64>,
    pub last_query_at: Option<String>,
    pub write_lock: TenantWriteLock,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PodTenantsBody {
    pub tenants: Vec<PodTenant>,
}

/// A statement running now. `tenant` is not passed on: the page's row carries
/// `tenant_id`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunningStatement {
    pub query_id: String,
    #[serde(skip_serializing)]
    pub tenant: String,
    pub user: Option<String>,
    pub workload: Option<String>,
    pub state: String,
    pub started_at: Option<String>,
    pub elapsed_ms: u64,
    pub state_ms: u64,
    pub in_transaction: bool,
    pub holds_write_lock: bool,
    pub op: Option<String>,
    pub statement: Option<String>,
    /// How far the statement is, 0 to 100. Absent while it is queued or waiting for the
    /// write lock, when the engine cannot estimate the plan, and from an engine that
    /// does not report it. A value outside 0 to 100 is absent too. Never `0` for "unknown".
    #[serde(
        deserialize_with = "lenient_percent",
        skip_serializing_if = "Option::is_none"
    )]
    pub progress_percent: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LockHolder {
    pub query_id: Option<String>,
    pub user: Option<String>,
    pub in_transaction: bool,
    pub idle: bool,
}

/// A tenant whose write lock is held now. `tenant` as on [`RunningStatement`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WriteLock {
    #[serde(skip_serializing)]
    pub tenant: String,
    pub held_ms: u64,
    pub holder: LockHolder,
    pub waiting: u64,
    pub longest_wait_ms: Option<u64>,
}

/// `GET /api/v1/activity`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ActivityBody {
    pub statements: Vec<RunningStatement>,
    pub write_locks: Vec<WriteLock>,
    pub truncated: bool,
}

/// A finished statement. `tenant` as on [`RunningStatement`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FinishedQuery {
    pub query_id: String,
    #[serde(skip_serializing)]
    pub tenant: String,
    pub user: Option<String>,
    pub workload: Option<String>,
    pub op: Option<String>,
    pub finished_at: String,
    pub elapsed_ms: u64,
    pub queue_wait_ms: Option<u64>,
    pub write_lock_wait_ms: Option<u64>,
    pub rows: Option<u64>,
    pub outcome: String,
    pub error_class: Option<String>,
    pub served_from: Option<String>,
    pub fingerprint: String,
    pub statement: Option<String>,
    /// What the statement cost, each figure present only when the engine reported it.
    #[serde(flatten)]
    pub cost: CostFigures,
}

/// `GET /api/v1/queries`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct QueriesBody {
    pub kind: Option<String>,
    pub slow_threshold_ms: Option<u64>,
    pub queries: Vec<FinishedQuery>,
}

/// One row of the statement statistics, per (tenant, fingerprint).
/// `tenant` as on [`RunningStatement`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatementStat {
    #[serde(skip_serializing)]
    pub tenant: String,
    pub fingerprint: String,
    pub op: Option<String>,
    pub statement: Option<String>,
    pub calls: u64,
    pub errors: u64,
    pub total_ms: f64,
    pub mean_ms: f64,
    pub max_ms: f64,
    pub rows: u64,
    pub first_seen: String,
    pub last_seen: String,
}

/// `GET /api/v1/statements`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StatementsBody {
    pub since: Option<String>,
    pub tracked: Option<u64>,
    pub evicted: Option<u64>,
    pub statements: Vec<StatementStat>,
}
