import { apiClient } from "./axios";

/** Whether one read against Airhouse answered. */
export interface StatsSource {
  state: "ok" | "unavailable" | "not_configured";
  reason: string | null;
}

export interface StatsSources {
  health: StatsSource;
  usage: StatsSource;
  runs: StatsSource;
  events: StatsSource;
  data_planes: StatsSource;
}

/** Totals over the tenants the caller may see. `null` is "not measured", never zero. */
export interface StatsFleet {
  tenants: number;
  /** Tenants Airhouse could not read. Their numbers are missing from every total. */
  unread: number;
  /** Tenants whose compaction has stopped merging files. `null`: the history was not read. */
  stalled: number | null;
  tier: string | null;
  bytes: number | null;
  rows: number | null;
  writes_24h: number | null;
  live_files: number | null;
  backlog_files: number | null;
  health_age_secs: number | null;
  /** Writes that waited over a minute for a tenant's write lock, since the pods started. */
  long_write_lock_waits: number | null;
}

export interface TenantHealth {
  tier: string;
  reasons: string[];
  live_files: number;
  small_files: number;
  backlog_files: number;
  unplannable_small_files: number;
  snapshot_depth: number | null;
}

export interface SchemaUsage {
  schema: string;
  tables: number;
  bytes: number;
  rows: number;
  live_files: number;
  writes_24h: number;
}

export interface TableUsage {
  schema: string;
  table: string;
  bytes: number;
  rows: number;
  live_files: number;
  writes_24h: number;
  upserting: boolean;
}

export interface TenantUsage {
  tables: number;
  live_files: number;
  rows: number;
  bytes: number;
  writes_24h: number;
  tables_upserting: number;
  last_write_at: string | null;
  schemas: SchemaUsage[];
  top_tables: TableUsage[];
}

export interface TenantCompaction {
  last_run_at: string;
  last_stop_reason: string;
  last_duration_ms: number;
  /** `null` when no run in the history Airhouse returned merged a file. */
  last_merged_at: string | null;
  runs_without_merge: number;
  runs_seen: number;
  stalled: boolean;
}

export interface TenantStats {
  tenant_id: string;
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  /** False when Oxy has a tenant row that neither Airhouse report lists. */
  known_to_airhouse: boolean;
  health: TenantHealth | null;
  health_error: string | null;
  usage: TenantUsage | null;
  usage_error: string | null;
  compaction: TenantCompaction | null;
  /** `null` when the data-plane pods are not read. */
  queries: { total: number; rejected: number } | null;
}

/** One data-plane pod's counters. They count from the pod's start. */
export interface PodCounters {
  version: string;
  uptime_secs: number;
  queries_active: number;
  queries_total: number;
  queries_failed: number;
  queries_timed_out: number;
  queries_rejected: number;
  max_concurrent_queries: number;
  connections_active: number;
  connections_rejected: number;
  connections_queued: number | null;
  tenant_connection_refusals: number | null;
  cache_hit_ratio: number;
  circuit_breaker_state: string;
  circuit_breaker_trips: number;
  instances_resident: number | null;
  max_instances: number | null;
  instance_evictions: number | null;
  write_lock_waits: number | null;
  long_write_lock_waits: number | null;
  write_lock_holds: number | null;
  long_write_lock_holds: number | null;
}

export interface PodStats {
  address: string;
  error: string | null;
  counters: PodCounters | null;
}

export interface PoolStats {
  name: string;
  host: string;
  error: string | null;
  pods: PodStats[];
}

export interface MaintenanceRun {
  tenant_id: string;
  workspace_name: string | null;
  started_at: string;
  duration_ms: number;
  units_planned: number;
  units_committed: number;
  units_failed: number;
  files_eliminated: number;
  backlog_files_before: number;
  backlog_files_after: number;
  bytes_reclaimed: number;
  stop_reason: string;
  dry_run: boolean;
}

/** A set of files the compactor has given up merging. */
export interface CompactionEvent {
  tenant_id: string;
  workspace_name: string | null;
  table_id: number;
  detail: string;
  files: number;
  first_seen: string;
  last_seen: string;
  seen_count: number;
}

export interface AirhouseStats {
  generated_at: string;
  /** False when this deployment has no Airhouse. */
  configured: boolean;
  version: string | null;
  sources: StatsSources;
  fleet: StatsFleet;
  /** Worst first. */
  tenants: TenantStats[];
  data_planes: PoolStats[];
  /** Newest first. */
  runs: MaintenanceRun[];
  events: CompactionEvent[];
}

export async function getAirhouseStats(): Promise<AirhouseStats> {
  const response = await apiClient.get("/admin/airhouse/stats");
  const data = response.data as AirhouseStats | undefined;
  if (!data || !Array.isArray(data.tenants)) {
    throw new Error(
      "GET /admin/airhouse/stats did not return stats. The server is probably running a " +
        "build without this route. Restart it."
    );
  }
  return data;
}
