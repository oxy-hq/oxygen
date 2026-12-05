import type {
  Finding,
  MaintenanceRun,
  MonitorActivity,
  MonitorMaintenance,
  MonitorOverview,
  MonitorPod,
  MonitorPods,
  MonitorSource,
  MonitorTenant,
  MonitorTenantDetail,
  MonitorTenantsResponse,
  PodBody,
  Query,
  SeriesPoint,
  Statement,
  StatementStat,
  TenantNames
} from "@/services/api/airhouseMonitor";

export const ok: MonitorSource = { state: "ok", reason: null };
export const failed = (reason = "Airhouse answered 503: pool timed out"): MonitorSource => ({
  state: "unavailable",
  reason
});

/** A source the overview's quick part did not ask. */
export const pending: MonitorSource = { state: "pending", reason: null };

const GENERATED_AT = "2026-12-04T18:00:00Z";
const GIB = 1024 ** 3;

/** Names for a tenant, the way the server joins them. */
export const names = (id: string, workspace: string | null, org: string | null): TenantNames => ({
  tenant_id: id,
  workspace_id: workspace ? `w-${id}` : null,
  workspace_name: workspace,
  org_id: org ? `o-${id}` : null,
  org_name: org
});

export const POKEHOUSE = names("oxy-ws-pokehouse", "prod", "Poke House");
export const ACME = names("oxy-ws-acme", "default", "Acme");
export const INITECH = names("oxy-ws-initech", null, null);

const SILENT_MINUTES = new Set([20, 21]);

type MinuteCounts = Omit<SeriesPoint, "t" | "rejected">;

const SILENT: MinuteCounts = {
  queries: 0,
  failed: 0,
  timed_out: 0,
  p50_ms: null,
  p95_ms: null,
  active_max: 0,
  write_lock_wait_max_ms: null
};

const busyMinute = (i: number): MinuteCounts => ({
  queries: 8 + ((i * 7) % 13),
  failed: i % 11 === 0 ? 2 : 0,
  timed_out: i % 23 === 0 ? 1 : 0,
  p50_ms: 40 + (i % 5) * 6,
  p95_ms: 180 + ((i * 13) % 90),
  active_max: 2 + (i % 4),
  write_lock_wait_max_ms: (i % 9) * 40
});

/** Sixty minutes of traffic, with two silent minutes (no queries, so no percentiles). */
export function seriesPoints(count = 60, endAt = "2026-12-04T17:59:00Z"): SeriesPoint[] {
  const end = Date.parse(endAt);
  return Array.from({ length: count }, (_, i) => ({
    t: new Date(end - (count - 1 - i) * 60_000).toISOString(),
    rejected: 0,
    ...(SILENT_MINUTES.has(i) ? SILENT : busyMinute(i))
  }));
}

export function historyPoints(count = 30) {
  const end = Date.parse("2026-12-04T00:00:00Z");
  return Array.from({ length: count }, (_, i) => ({
    t: new Date(end - (count - 1 - i) * 86_400_000).toISOString(),
    bytes: (700 + i * 1.3) * GIB,
    rows: 4_000_000 + i * 120_000,
    live_files: 9_000 + i * 40,
    backlog_files: i < 5 ? null : 200 + i * 6,
    tenants: 6
  }));
}

export const finding = (over: Partial<Finding> = {}): Finding => ({
  kind: "compaction_stalled",
  severity: "danger",
  title: "Poke House / prod compaction stalled",
  detail: "merged nothing in its last 16 runs, 1,204 files waiting",
  target: { page: "tenant", tenant_id: POKEHOUSE.tenant_id },
  ...over
});

export const FINDINGS: Finding[] = [
  finding(),
  finding({
    kind: "write_lock_held",
    title: "Poke House / prod write lock held 4m 10s",
    detail: "idle transaction by svc_app, 2 writers waiting",
    target: { page: "activity", tenant_id: POKEHOUSE.tenant_id }
  }),
  finding({
    kind: "connections_near_limit",
    severity: "warn",
    title: "airhouse-dp-1 connections at 92% of the limit",
    detail: "184 of 200",
    target: { page: "pods", tenant_id: null }
  })
];

export const overview = (over: Partial<MonitorOverview> = {}): MonitorOverview => ({
  generated_at: GENERATED_AT,
  configured: true,
  api: "v1",
  version: "0.1.58",
  sources: { fleet: ok, pods: ok, history: ok },
  fleet: {
    tenants: 6,
    unreadable: 0,
    tier: "critical",
    bytes: 742 * GIB,
    rows: 8_400_000,
    live_files: 11_000,
    tables: 41,
    writes_24h: 52_000,
    backlog_files: 1_300,
    stalled_tenants: 1,
    unmergeable_file_sets: 2
  },
  traffic: {
    window_minutes: 5,
    pods: 3,
    pods_unreachable: 0,
    queries_per_min: 12.4,
    failed_ratio: 0.002,
    p95_ms: 250,
    queries_active: 3,
    queries_queued: 0,
    max_concurrent: 144,
    connections_active: 42,
    connections_max: 400,
    write_locks_held: 1,
    writes_waiting: 2,
    long_lock_waits: 1
  },
  series: { interval_secs: 60, points: seriesPoints() },
  history: { interval_secs: 86_400, points: historyPoints() },
  findings: FINDINGS,
  ...over
});

/**
 * The overview's quick part: what the pods answered, with the tenants' totals and the
 * history not asked. Its findings are the ones the pods' numbers make.
 */
export const overviewPodsPart = (over: Partial<MonitorOverview> = {}): MonitorOverview =>
  overview({
    sources: { fleet: pending, pods: ok, history: pending },
    fleet: {
      tenants: 0,
      unreadable: 0,
      tier: null,
      bytes: null,
      rows: null,
      live_files: null,
      tables: null,
      writes_24h: null,
      backlog_files: null,
      stalled_tenants: null,
      unmergeable_file_sets: null
    },
    history: null,
    findings: FINDINGS.filter((f) => f.kind === "connections_near_limit"),
    ...over
  });

export const tenant = (over: Partial<MonitorTenant> = {}): MonitorTenant => ({
  ...ACME,
  known_to_airhouse: true,
  status: "active",
  tier: "healthy",
  reasons: [],
  health_error: null,
  usage_error: null,
  storage: { bytes: 80 * GIB, rows: 900_000, live_files: 1_400, tables: 6 },
  writes_24h: 4_200,
  last_write_at: "2026-12-04T17:58:00Z",
  compaction: {
    backlog_files: 12,
    backlog_bytes: 40_000_000,
    small_files: 12,
    unplannable_small_files: 0,
    snapshot_depth: 9
  },
  maintenance: {
    last_run_at: "2026-12-04T17:30:00Z",
    last_stop_reason: "Drained",
    last_duration_ms: 4_000,
    last_merged_at: "2026-12-04T17:30:00Z",
    runs_without_merge: 0,
    runs_seen: 6,
    stalled: false
  },
  traffic: {
    queries_1h: 420,
    failed_1h: 3,
    timed_out_1h: 0,
    rejected_1h: 0,
    p95_ms: 210,
    active_queries: 1,
    sessions: 4,
    write_lock_held_ms: null,
    writes_waiting: 0,
    long_lock_waits: 0
  },
  ...over
});

/** Six tenants, worst first, as the server returns them. */
export const FLEET_TENANTS: MonitorTenant[] = [
  tenant({
    ...POKEHOUSE,
    tier: "critical",
    reasons: ["many small files (3 tables)"],
    storage: { bytes: 410 * GIB, rows: 6_000_000, live_files: 7_800, tables: 18 },
    writes_24h: 31_000,
    compaction: {
      backlog_files: 1_204,
      backlog_bytes: 9_000_000_000,
      small_files: 1_204,
      unplannable_small_files: 40,
      snapshot_depth: 31
    },
    maintenance: {
      last_run_at: "2026-12-04T17:30:00Z",
      last_stop_reason: "Stalled",
      last_duration_ms: 496_000,
      last_merged_at: null,
      runs_without_merge: 16,
      runs_seen: 16,
      stalled: true
    },
    traffic: {
      queries_1h: 2_100,
      failed_1h: 14,
      timed_out_1h: 2,
      rejected_1h: 0,
      p95_ms: 1_800,
      active_queries: 2,
      sessions: 12,
      write_lock_held_ms: 250_000,
      writes_waiting: 2,
      long_lock_waits: 3
    }
  }),
  tenant({
    ...names("oxy-ws-globex", "analytics", "Globex"),
    tier: "warning",
    reasons: ["many snapshots"],
    storage: { bytes: 150 * GIB, rows: 1_500_000, live_files: 1_900, tables: 9 },
    writes_24h: 9_800
  }),
  tenant({ ...ACME }),
  tenant({
    ...INITECH,
    storage: { bytes: 22 * GIB, rows: 120_000, live_files: 300, tables: 3 },
    writes_24h: 0,
    traffic: null
  }),
  tenant({
    ...names("oxy-ws-umbrella", "default", "Umbrella"),
    storage: { bytes: 5 * GIB, rows: 12_000, live_files: 60, tables: 2 },
    writes_24h: 12
  }),
  tenant({
    ...names("oxy-ws-hooli", "scratch", "Hooli"),
    known_to_airhouse: false,
    status: null,
    tier: null,
    storage: null,
    writes_24h: null,
    last_write_at: null,
    compaction: null,
    maintenance: null,
    traffic: null
  })
];

export const tenantsResponse = (
  over: Partial<MonitorTenantsResponse> = {}
): MonitorTenantsResponse => ({
  generated_at: GENERATED_AT,
  api: "v1",
  sources: { fleet: ok, pods: ok, health: ok, usage: ok, runs: ok },
  total: (over.tenants ?? FLEET_TENANTS).length,
  truncated: false,
  tenants: FLEET_TENANTS,
  ...over
});

export const run = (over: Partial<MaintenanceRun> = {}): MaintenanceRun => ({
  started_at: "2026-12-04T17:30:00Z",
  duration_ms: 496_000,
  units_planned: 0,
  units_committed: 0,
  units_conflicted: 0,
  units_failed: 0,
  files_eliminated: 0,
  backlog_files_before: 1_204,
  backlog_files_after: 1_204,
  snapshots_expired: 0,
  objects_deleted: 0,
  bytes_reclaimed: 0,
  delete_failures: 0,
  stop_reason: "Stalled",
  dry_run: false,
  ...over
});

const SQL_SELECT = "select * from lake.main.orders where customer_id = ? and created_at > ?";
const SQL_INSERT = "insert into lake.main.events values (?, ?, ?)";

export const statement = (over: Partial<Statement> = {}): Statement => ({
  query_id: "ab12cd34",
  user: "svc_app",
  workload: "interactive",
  state: "running",
  started_at: "2026-12-04T17:59:40Z",
  elapsed_ms: 20_000,
  state_ms: 20_000,
  in_transaction: false,
  holds_write_lock: false,
  op: "SELECT",
  statement: SQL_SELECT,
  pod: "airhouse-dp-0",
  ...over
});

export const query = (over: Partial<Query> = {}): Query => ({
  query_id: "ef56ab78",
  user: "svc_app",
  workload: "interactive",
  op: "SELECT",
  finished_at: "2026-12-04T17:55:00Z",
  elapsed_ms: 4_200,
  queue_wait_ms: 10,
  write_lock_wait_ms: null,
  rows: 1_200,
  outcome: "ok",
  error_class: null,
  served_from: "execution",
  fingerprint: "9f2c1a7b",
  statement: SQL_SELECT,
  pod: "airhouse-dp-0",
  ...over
});

export const statementStat = (over: Partial<StatementStat> = {}): StatementStat => ({
  fingerprint: "9f2c1a7b",
  op: "SELECT",
  statement: SQL_SELECT,
  calls: 1_200,
  errors: 4,
  total_ms: 600_000,
  mean_ms: 500,
  max_ms: 9_000,
  rows: 340_000,
  first_seen: "2026-12-03T10:00:00Z",
  last_seen: "2026-12-04T17:59:00Z",
  ...over
});

export const activity = (over: Partial<MonitorActivity> = {}): MonitorActivity => ({
  generated_at: GENERATED_AT,
  api: "v1",
  sources: { pods: ok },
  write_locks: [
    {
      ...POKEHOUSE,
      pod: "airhouse-dp-0",
      held_ms: 250_000,
      holder: { query_id: "ab12cd34", user: "svc_app", in_transaction: true, idle: true },
      waiting: 2,
      longest_wait_ms: 200_000
    }
  ],
  running: [
    { ...statement({ state: "waiting_write_lock", elapsed_ms: 200_000 }), ...POKEHOUSE },
    {
      ...statement({ query_id: "cd34ef56", op: "INSERT", statement: SQL_INSERT, elapsed_ms: 900 }),
      ...ACME
    },
    { ...statement({ query_id: "11aa22bb", state: "queued", elapsed_ms: 100 }), ...ACME }
  ],
  slow: [
    { ...query(), ...POKEHOUSE },
    { ...query({ query_id: "99aa", elapsed_ms: 1_500, fingerprint: "aa" }), ...ACME }
  ],
  failed: [
    {
      ...query({
        outcome: "timeout",
        error_class: "statement_timeout",
        elapsed_ms: 60_000,
        write_lock_wait_ms: 58_000,
        rows: null,
        statement: SQL_INSERT
      }),
      ...POKEHOUSE
    },
    { ...query({ outcome: "error", error_class: "constraint_violation", rows: null }), ...ACME }
  ],
  top: [
    { ...statementStat(), ...POKEHOUSE },
    { ...statementStat({ fingerprint: "bb", statement: SQL_INSERT, total_ms: 150_000 }), ...ACME }
  ],
  slow_threshold_ms: 1_000,
  truncated: false,
  ...over
});

export const podBody = (over: Partial<PodBody> = {}): PodBody => ({
  name: "airhouse-dp-0",
  version: "0.1.58",
  process: {
    started_at: "2026-12-03T10:00:00Z",
    uptime_secs: 115_200,
    ready: true,
    draining: false,
    circuit_breaker: { state: "closed", trips: 0 }
  },
  queries: {
    active: 3,
    queued: 0,
    max_concurrent: 48,
    total: 981,
    succeeded: 979,
    failed: 2,
    timed_out: 0,
    rejected: 0
  },
  connections: { active: 14, queued: 0, max: 200, total: 3_000, rejected: 0 },
  execution: { threads: 16, in_flight: 4, queue_depth: 0 },
  instances: {
    resident: 3,
    live: 3,
    draining: 0,
    max: 8,
    builds: 12,
    build_failures: 0,
    evictions: 0,
    evictions_in_use: 0,
    worker_pool_exhausted: 0,
    spill_bytes: 0
  },
  cache: { hits: 640, misses: 360, hit_ratio: 0.64, memory_bytes: 100_000_000, rows: 5_000 },
  write_lock: {
    held: 1,
    waiting: 2,
    waits: 9_131,
    waits_over_60s: 3,
    holds: 9_131,
    holds_over_60s: 1,
    longest_current_hold_ms: 250_000,
    longest_current_wait_ms: 200_000
  },
  window: { minutes: 5, queries: 62, failed: 1, timed_out: 0, rejected: 0, latency_ms: null },
  series: {
    interval_secs: 60,
    points: seriesPoints().map((p) => ({
      ...p,
      p99_ms: p.p95_ms === null ? null : p.p95_ms + 100,
      connections_max: 14,
      queued_max: 0
    }))
  },
  ...over
});

const pod = (address: string, body: PodBody | null, error: string | null = null): MonitorPod => ({
  address,
  error,
  pod: body
});

export const pods = (over: Partial<MonitorPods> = {}): MonitorPods => ({
  generated_at: GENERATED_AT,
  api: "v1",
  sources: { pods: ok },
  pools: [
    {
      name: "serving",
      host: "airhouse-dp:8080",
      error: null,
      pods: [
        pod("10.0.0.1:8080", podBody()),
        pod(
          "10.0.0.2:8080",
          podBody({
            name: "airhouse-dp-1",
            connections: { active: 184, queued: 3, max: 200, total: 5_000, rejected: 4 }
          })
        )
      ]
    },
    {
      name: "analytics",
      host: "airhouse-dp-analytics:8080",
      error: null,
      pods: [pod("10.0.1.1:8080", null, "no answer from Airhouse")]
    }
  ],
  ...over
});

export const maintenance = (over: Partial<MonitorMaintenance> = {}): MonitorMaintenance => ({
  generated_at: GENERATED_AT,
  api: "v1",
  sources: { runs: ok, events: ok },
  runs: [
    { ...run(), ...POKEHOUSE },
    {
      ...run({
        stop_reason: "Drained",
        files_eliminated: 80,
        backlog_files_before: 80,
        backlog_files_after: 0,
        bytes_reclaimed: 2 * GIB,
        duration_ms: 4_000
      }),
      ...ACME
    }
  ],
  events: [
    {
      ...POKEHOUSE,
      table_id: 7,
      detail: "files larger than the merge limit",
      files: 12,
      first_seen: "2026-12-01T10:00:00Z",
      last_seen: "2026-12-04T17:00:00Z",
      seen_count: 40
    }
  ],
  ...over
});

export const tenantDetail = (over: Partial<MonitorTenantDetail> = {}): MonitorTenantDetail => ({
  generated_at: GENERATED_AT,
  api: "v1",
  sources: { fleet: ok, pods: ok, history: ok, usage: ok, runs: ok, events: ok },
  tenant: FLEET_TENANTS[0],
  schemas: [
    {
      schema: "main",
      tables: 18,
      bytes: 410 * GIB,
      rows: 6_000_000,
      live_files: 7_800,
      writes_24h: 31_000
    }
  ],
  tables: [
    {
      table_id: 7,
      schema: "main",
      table: "orders",
      bytes: 200 * GIB,
      rows: 3_000_000,
      live_files: 5_000,
      avg_file_bytes: 40_000_000,
      writes_24h: 20_000,
      delete_files: 4,
      upserting: true,
      last_write_at: "2026-12-04T17:58:00Z",
      tier: "warning",
      reasons: [
        "many small files: 1,204 files under 8 MiB are waiting to be merged into larger ones"
      ],
      small_files: 1_204,
      backlog_files: 1_204
    },
    {
      table_id: 8,
      schema: "main",
      table: "events",
      bytes: 100 * GIB,
      rows: 2_000_000,
      live_files: 2_000,
      avg_file_bytes: 50_000_000,
      writes_24h: 11_000,
      delete_files: 0,
      upserting: false,
      last_write_at: null,
      tier: null,
      reasons: [],
      small_files: null,
      backlog_files: null
    }
  ],
  runs: [run(), run({ started_at: "2026-12-04T16:30:00Z" })],
  events: maintenance().events.map(
    ({ table_id, detail, files, first_seen, last_seen, seen_count }) => ({
      table_id,
      detail,
      files,
      first_seen,
      last_seen,
      seen_count
    })
  ),
  history: {
    interval_secs: 86_400,
    points: historyPoints().map((p) => ({ ...p, writes_24h: 30_000 }))
  },
  running: [statement({ state: "waiting_write_lock" })],
  slow: [query()],
  top: [statementStat()],
  ...over
});
