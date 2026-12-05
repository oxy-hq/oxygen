import type {
  AirhouseStats,
  PodCounters,
  StatsSource,
  TenantStats
} from "@/services/api/airhouseStats";

const ok: StatsSource = { state: "ok", reason: null };

export const tenant = (over: Partial<TenantStats> = {}): TenantStats => ({
  tenant_id: "oxy-ws-acme",
  workspace_id: "w-1",
  workspace_name: "default",
  org_id: "o-1",
  org_name: "Acme",
  known_to_airhouse: true,
  health: {
    tier: "healthy",
    reasons: [],
    live_files: 120,
    small_files: 0,
    backlog_files: 0,
    unplannable_small_files: 0,
    snapshot_depth: 12
  },
  health_error: null,
  usage: {
    tables: 1,
    live_files: 120,
    rows: 14,
    bytes: 1200,
    writes_24h: 12,
    tables_upserting: 0,
    last_write_at: "2026-12-03T17:00:00Z",
    schemas: [
      { schema: "main", tables: 1, bytes: 1200, rows: 14, live_files: 120, writes_24h: 12 }
    ],
    top_tables: [
      {
        schema: "main",
        table: "orders",
        bytes: 1200,
        rows: 14,
        live_files: 120,
        writes_24h: 12,
        upserting: false
      }
    ]
  },
  usage_error: null,
  compaction: {
    last_run_at: "2026-12-03T17:30:00Z",
    last_stop_reason: "Drained",
    last_duration_ms: 4000,
    last_merged_at: "2026-12-03T17:30:00Z",
    runs_without_merge: 0,
    runs_seen: 4,
    stalled: false
  },
  queries: { total: 24, rejected: 0 },
  ...over
});

export const counters = (over: Partial<PodCounters> = {}): PodCounters => ({
  version: "0.1.57",
  uptime_secs: 86_400,
  queries_active: 3,
  queries_total: 981,
  queries_failed: 2,
  queries_timed_out: 0,
  queries_rejected: 0,
  max_concurrent_queries: 48,
  connections_active: 12,
  connections_rejected: 0,
  connections_queued: 0,
  tenant_connection_refusals: 0,
  cache_hit_ratio: 0.64,
  circuit_breaker_state: "Closed",
  circuit_breaker_trips: 0,
  instances_resident: 2,
  max_instances: 3,
  instance_evictions: 0,
  write_lock_waits: 9131,
  long_write_lock_waits: 0,
  write_lock_holds: 9131,
  long_write_lock_holds: 0,
  ...over
});

export const stats = (over: Partial<AirhouseStats> = {}): AirhouseStats => ({
  generated_at: "2026-12-03T18:00:00Z",
  configured: true,
  version: "0.1.57",
  sources: { health: ok, usage: ok, runs: ok, events: ok, data_planes: ok },
  fleet: {
    tenants: 1,
    unread: 0,
    stalled: 0,
    tier: "healthy",
    bytes: 1200,
    rows: 14,
    writes_24h: 12,
    live_files: 120,
    backlog_files: 0,
    health_age_secs: 60,
    long_write_lock_waits: 0
  },
  tenants: [tenant()],
  data_planes: [
    {
      name: "serving",
      host: "dp:8080",
      error: null,
      pods: [{ address: "10.0.0.1:8080", error: null, counters: counters() }]
    }
  ],
  runs: [],
  events: [],
  ...over
});
