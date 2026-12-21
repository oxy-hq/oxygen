import { apiClient } from "./axios";

/**
 * Types for the admin Airhouse monitoring endpoints (`/admin/airhouse/monitor/*`).
 * Unknown is `null`, never `0`: a source that did not answer is named in `sources`
 * and the numbers read from it are `null`.
 */

export interface MonitorSource {
  /**
   * `pending`: not asked in this answer. Only the overview's quick part says it, for
   * what the full answer reads; the page shows those numbers as still being read.
   */
  state: "ok" | "unavailable" | "not_configured" | "unsupported" | "pending";
  reason: string | null;
  /**
   * How old what the source answered is, in seconds. Only on the `health` source:
   * Airhouse serves its earlier scan while it scans again, so `ok` can be old.
   */
  age_secs?: number | null;
}

/** The names Oxy has for a tenant. All `null` when Oxy has no workspace for it. */
export interface TenantNames {
  tenant_id: string;
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
}

export type FindingKind =
  | "source_unavailable"
  | "tenant_unreadable"
  | "compaction_stalled"
  | "write_lock_held"
  | "pod_unreachable"
  | "breaker_open"
  | "connections_near_limit"
  | "queries_queued"
  | "error_rate_high"
  | "tier_critical";

export interface Finding {
  kind: FindingKind;
  severity: "danger" | "warn";
  title: string;
  detail: string | null;
  target: {
    page: "tenant" | "activity" | "pods" | "maintenance";
    tenant_id: string | null;
  };
}

export interface FleetSummary {
  tenants: number;
  unreadable: number;
  tier: "healthy" | "warning" | "critical" | null;
  bytes: number | null;
  rows: number | null;
  live_files: number | null;
  tables: number | null;
  writes_24h: number | null;
  backlog_files: number | null;
  stalled_tenants: number | null;
  unmergeable_file_sets: number | null;
}

export interface TrafficSummary {
  window_minutes: number;
  pods: number;
  pods_unreachable: number;
  queries_per_min: number | null;
  failed_ratio: number | null;
  p95_ms: number | null;
  queries_active: number;
  queries_queued: number;
  max_concurrent: number | null;
  connections_active: number;
  connections_max: number | null;
  write_locks_held: number;
  writes_waiting: number;
  long_lock_waits: number | null;
}

/** One minute of traffic. Counts are `0` for a minute with no queries; percentiles are `null`. */
export interface SeriesPoint {
  t: string;
  queries: number;
  failed: number;
  timed_out: number;
  rejected: number;
  p50_ms: number | null;
  p95_ms: number | null;
  active_max: number;
  write_lock_wait_max_ms: number | null;
}

export interface Series {
  interval_secs: number;
  points: SeriesPoint[];
}

export interface FleetHistoryPoint {
  t: string;
  bytes: number;
  rows: number;
  live_files: number;
  backlog_files: number | null;
  tenants: number;
}

export interface FleetHistory {
  interval_secs: number;
  points: FleetHistoryPoint[];
}

export interface TenantHistoryPoint {
  t: string;
  bytes: number;
  rows: number;
  live_files: number;
  backlog_files: number | null;
  writes_24h: number | null;
}

export interface TenantHistory {
  interval_secs: number;
  points: TenantHistoryPoint[];
}

export interface MonitorOverview {
  generated_at: string;
  /** False when this deployment has no Airhouse. */
  configured: boolean;
  /** `legacy`: the control plane predates `/api/v1`. `null`: not configured or no answer. */
  api: "v1" | "legacy" | null;
  version: string | null;
  sources: {
    fleet: MonitorSource;
    pods: MonitorSource;
    history: MonitorSource;
    /** The scan behind the tiers and the backlog, with its age. */
    health?: MonitorSource;
  };
  fleet: FleetSummary;
  traffic: TrafficSummary | null;
  series: Series | null;
  history: FleetHistory | null;
  /** Worst first. */
  findings: Finding[];
}

export interface TenantStorage {
  bytes: number;
  rows: number;
  live_files: number;
  tables: number;
}

export interface TenantCompaction {
  backlog_files: number;
  backlog_bytes: number;
  small_files: number;
  unplannable_small_files: number;
  snapshot_depth: number | null;
}

export interface TenantMaintenance {
  last_run_at: string;
  last_stop_reason: string;
  last_duration_ms: number;
  /** `null` when no run in the history Airhouse returned merged a file. */
  last_merged_at: string | null;
  runs_without_merge: number;
  runs_seen: number;
  stalled: boolean;
}

export interface TenantTraffic {
  queries_1h: number;
  failed_1h: number;
  timed_out_1h: number;
  rejected_1h: number;
  p95_ms: number | null;
  active_queries: number;
  sessions: number | null;
  write_lock_held_ms: number | null;
  writes_waiting: number;
  long_lock_waits: number;
}

export interface MonitorTenant extends TenantNames {
  /** False when Airhouse answered that it has no such tenant. `null` when the read failed, so Oxy cannot tell. */
  known_to_airhouse: boolean | null;
  status: string | null;
  tier: "healthy" | "warning" | "critical" | null;
  reasons: string[];
  health_error: string | null;
  usage_error: string | null;
  storage: TenantStorage | null;
  writes_24h: number | null;
  last_write_at: string | null;
  compaction: TenantCompaction | null;
  maintenance: TenantMaintenance | null;
  /** `null` when the pods were not read, or when no pod has served the tenant. */
  traffic: TenantTraffic | null;
}

export interface MonitorTenantsResponse {
  generated_at: string;
  api: "v1" | "legacy" | null;
  sources: {
    fleet: MonitorSource;
    pods: MonitorSource;
    /** Not ok: the Stored, Rows and Files columns have no numbers. */
    usage: MonitorSource;
    /** Not ok: no tier or backlog. */
    health: MonitorSource;
    /** Not ok: no maintenance columns. */
    runs: MonitorSource;
  };
  /** Airhouse's order, worst first. */
  /** The caller's tenants before the server's cap. */
  total: number;
  /** `tenants` is the first rows of `total`, in the server's order (worst first). */
  truncated: boolean;
  tenants: MonitorTenant[];
}

export interface TenantSchema {
  schema: string;
  tables: number;
  bytes: number;
  rows: number;
  live_files: number;
  writes_24h: number;
}

export interface TenantTable {
  table_id: number;
  schema: string;
  table: string;
  bytes: number;
  rows: number;
  live_files: number;
  avg_file_bytes: number;
  writes_24h: number;
  delete_files: number;
  upserting: boolean;
  last_write_at: string | null;
  tier: "warning" | "critical" | null;
  reasons: string[];
  small_files: number | null;
  backlog_files: number | null;
}

export interface MaintenanceRun {
  started_at: string;
  duration_ms: number;
  units_planned: number;
  units_committed: number;
  units_conflicted: number;
  units_failed: number;
  files_eliminated: number;
  backlog_files_before: number;
  backlog_files_after: number;
  snapshots_expired: number;
  objects_deleted: number;
  bytes_reclaimed: number;
  delete_failures: number;
  stop_reason: string;
  dry_run: boolean;
}

/** A set of files the compactor has given up merging. */
export interface CompactionEvent {
  table_id: number;
  detail: string;
  files: number;
  first_seen: string;
  last_seen: string;
  seen_count: number;
}

/** A statement running now. Its text has literal values replaced by `?`. */
export interface Statement {
  query_id: string;
  user: string | null;
  workload: string | null;
  state: "queued" | "waiting_write_lock" | "running";
  started_at: string | null;
  elapsed_ms: number;
  state_ms: number;
  in_transaction: boolean;
  holds_write_lock: boolean;
  op: string | null;
  statement: string | null;
  pod: string;
  /**
   * How far the statement is, 0 to 100. Absent (never `0`) while it is queued or waits
   * for the write lock, when the engine cannot estimate the plan, and from an engine
   * that does not report it.
   */
  progress_percent?: number;
  /**
   * The pod's `ip:port`, which a cancel names so it reaches the pod that runs
   * the statement. Absent when the server did not send one.
   */
  pod_address?: string;
}

/**
 * What a finished statement cost. Every figure is absent when the engine did not
 * report it: an older engine sends none, and a statement that failed before it was
 * planned has none. Absent is not `0`: a measured zero is sent as `0`.
 */
export interface QueryCost {
  /** Bytes read from storage (object store, local files, the catalog). */
  bytes_read?: number;
  /** Object-store requests. */
  read_requests?: number;
  bytes_written?: number;
  rows_scanned?: number;
  /** CPU time summed over the engine's threads, in seconds. */
  cpu_seconds?: number;
  peak_memory_bytes?: number;
  /** Peak size of what spilled to disk. */
  peak_temp_bytes?: number;
  /** `true` only when the result cache answered. */
  from_cache?: boolean;
}

/** A finished statement. */
export interface Query extends QueryCost {
  query_id: string;
  user: string;
  workload: string;
  op: string;
  finished_at: string;
  elapsed_ms: number;
  queue_wait_ms: number | null;
  write_lock_wait_ms: number | null;
  rows: number | null;
  outcome: "ok" | "error" | "timeout" | "rejected";
  error_class: string | null;
  served_from: "cache" | "execution" | null;
  fingerprint: string;
  statement: string;
  pod: string;
}

/** Statistics for one statement shape since the pod started, merged over pods. */
export interface StatementStat {
  fingerprint: string;
  op: string;
  statement: string;
  calls: number;
  errors: number;
  total_ms: number;
  mean_ms: number;
  max_ms: number;
  rows: number;
  first_seen: string;
  last_seen: string;
}

export interface MonitorTenantDetail {
  generated_at: string;
  api: "v1" | "legacy" | null;
  sources: {
    fleet: MonitorSource;
    pods: MonitorSource;
    history: MonitorSource;
    usage: MonitorSource;
    runs: MonitorSource;
    events: MonitorSource;
  };
  tenant: MonitorTenant;
  /** `null`: Airhouse could not read the list (`sources.usage`). `[]`: read, and empty. */
  schemas: TenantSchema[] | null;
  /** `null`: not read (`sources.usage`). */
  tables: TenantTable[] | null;
  /** Newest first. `null`: not read (`sources.runs`). */
  runs: MaintenanceRun[] | null;
  /** `null`: not read (`sources.events`). */
  events: CompactionEvent[] | null;
  history: TenantHistory | null;
  running: Statement[];
  slow: Query[];
  top: StatementStat[];
}

export interface WriteLock extends TenantNames {
  pod: string;
  held_ms: number;
  holder: {
    query_id: string | null;
    user: string | null;
    in_transaction: boolean;
    /** A transaction holds the lock and none of its statements is running. */
    idle: boolean;
  };
  waiting: number;
  longest_wait_ms: number | null;
}

export interface MonitorActivity {
  generated_at: string;
  api: "v1" | "legacy" | null;
  sources: { pods: MonitorSource };
  write_locks: WriteLock[];
  running: (Statement & TenantNames)[];
  slow: (Query & TenantNames)[];
  failed: (Query & TenantNames)[];
  top: (StatementStat & TenantNames)[];
  slow_threshold_ms: number | null;
  truncated: boolean;
}

export interface PodBody {
  name: string | null;
  version: string | null;
  process: {
    started_at: string | null;
    uptime_secs: number;
    ready: boolean;
    draining: boolean;
    circuit_breaker: { state: "closed" | "half_open" | "open"; trips: number };
  };
  queries: {
    active: number;
    queued: number;
    max_concurrent: number;
    total: number;
    succeeded: number;
    failed: number;
    timed_out: number;
    rejected: number;
  };
  connections: {
    active: number;
    queued: number;
    max: number | null;
    total: number;
    rejected: number;
  };
  execution: { threads: number; in_flight: number; queue_depth: number };
  instances: {
    resident: number;
    live: number;
    draining: number;
    max: number;
    builds: number;
    build_failures: number;
    evictions: number;
    evictions_in_use: number;
    worker_pool_exhausted: number;
    spill_bytes: number;
  };
  cache: {
    hits: number;
    misses: number;
    hit_ratio: number | null;
    memory_bytes: number;
    rows: number;
  };
  write_lock: {
    held: number;
    waiting: number;
    waits: number;
    waits_over_60s: number | null;
    holds: number;
    holds_over_60s: number | null;
    longest_current_hold_ms: number | null;
    longest_current_wait_ms: number | null;
  };
  window: {
    minutes: number;
    queries: number;
    failed: number;
    timed_out: number;
    rejected: number;
    latency_ms: { p50: number; p95: number; p99: number } | null;
  };
  series: {
    interval_secs: number;
    points: (SeriesPoint & {
      p99_ms: number | null;
      connections_max: number;
      queued_max: number;
    })[];
  };
}

export interface MonitorPod {
  address: string;
  /** Why the pod has no body: no answer, or an older build without the API. */
  error: string | null;
  pod: PodBody | null;
}

export interface MonitorPool {
  name: string;
  host: string;
  error: string | null;
  pods: MonitorPod[];
}

export interface MonitorPods {
  generated_at: string;
  api: "v1" | "legacy" | null;
  sources: { pods: MonitorSource };
  pools: MonitorPool[];
}

export interface MonitorMaintenance {
  generated_at: string;
  api: "v1" | "legacy" | null;
  sources: { runs: MonitorSource; events: MonitorSource };
  runs: (MaintenanceRun & TenantNames)[];
  events: (CompactionEvent & TenantNames)[];
}

const BASE = "/admin/airhouse/monitor";

/** Reads one endpoint, and says which one when the server answered something else. */
async function read<T>(path: string, isShaped: (data: T) => boolean): Promise<T> {
  const response = await apiClient.get(`${BASE}${path}`);
  const data = response.data as T | undefined;
  if (!data || !isShaped(data)) {
    throw new Error(
      `GET ${BASE}${path} did not return monitoring data. The server is probably running a ` +
        "build without this route. Restart it."
    );
  }
  return data;
}

/**
 * The overview. `part: "pods"` asks only for what the data-plane pods answer (traffic,
 * the last hour, their findings), which is quick; the tenants' totals and the 30-day
 * history come back `pending`. No part is the full answer.
 */
export const getMonitorOverview = (part?: "pods") =>
  read<MonitorOverview>(part ? `?part=${part}` : "", (d) => Array.isArray(d.findings));

export const getMonitorTenants = () =>
  read<MonitorTenantsResponse>("/tenants", (d) => Array.isArray(d.tenants));

export const getMonitorTenant = (tenantId: string) =>
  read<MonitorTenantDetail>(`/tenants/${encodeURIComponent(tenantId)}`, (d) => !!d.tenant);

export const getMonitorActivity = () =>
  read<MonitorActivity>("/activity", (d) => Array.isArray(d.write_locks));

export const getMonitorPods = () => read<MonitorPods>("/pods", (d) => Array.isArray(d.pools));

export const getMonitorMaintenance = () =>
  read<MonitorMaintenance>("/maintenance", (d) => Array.isArray(d.runs));
