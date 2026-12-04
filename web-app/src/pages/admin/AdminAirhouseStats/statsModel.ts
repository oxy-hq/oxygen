import type {
  AirhouseStats,
  PodCounters,
  StatsSource,
  StatsSources,
  TenantStats
} from "@/services/api/airhouseStats";
import type { AdminKpi } from "../components/AdminKpiStrip";
import type { AdminProblem } from "../components/AdminToneTag";
import { countOf, formatCount, relativeTime } from "../utils";

/** Binary units, as the object store states sizes. */
export function formatBytes(bytes: number): string {
  const units = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
  let value = Math.abs(bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${Math.round(value)} B` : `${value.toFixed(1)} ${units[unit]}`;
}

/** "45 ms", "8.3 s", "8 min 16 s", "3 h 5 min", "2 d 4 h". */
export function formatDuration(ms: number): string {
  if (ms < 1000) return `${Math.round(ms)} ms`;
  const secs = ms / 1000;
  if (secs < 60) return `${secs.toFixed(1)} s`;
  const whole = Math.floor(secs);
  if (whole < 3600) return `${Math.floor(whole / 60)} min ${whole % 60} s`;
  if (whole < 86_400) return `${Math.floor(whole / 3600)} h ${Math.floor((whole % 3600) / 60)} min`;
  return `${Math.floor(whole / 86_400)} d ${Math.floor((whole % 86_400) / 3600)} h`;
}

/** "07:01:39 UTC": when the server read Airhouse, on the clock the top bar shows. */
export function readAt(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : `${d.toISOString().slice(11, 19)} UTC`;
}

/** The workspace a tenant belongs to, or its Airhouse id when Oxy has no row for it. */
export function tenantName(t: Pick<TenantStats, "workspace_name" | "org_name" | "tenant_id">) {
  if (!t.workspace_name) return t.tenant_id;
  return t.org_name ? `${t.org_name} / ${t.workspace_name}` : t.workspace_name;
}

/** Why a tenant is flagged, in sentences: the read errors, then Airhouse's own reasons. */
export function tenantReasons(t: TenantStats): string[] {
  const reasons: string[] = [];
  if (!t.known_to_airhouse) {
    reasons.push("Oxy has this tenant, and neither Airhouse report lists it.");
  }
  if (t.health_error) reasons.push(`File health not read: ${t.health_error}`);
  if (t.usage_error) reasons.push(`Storage not read: ${t.usage_error}`);
  return [...reasons, ...(t.health?.reasons ?? [])];
}

/** When a tenant's compaction last merged a file, as the table's cell reads. */
export function lastMerge(c: TenantStats["compaction"]): string {
  if (!c) return "—";
  if (c.last_merged_at) return relativeTime(c.last_merged_at);
  return `none in ${countOf(c.runs_seen, "run")}`;
}

/**
 * What is wrong with a tenant, worst first. Empty for a tenant that is fine:
 * a healthy tier is the default and gets no tag.
 */
export function tenantProblems(t: TenantStats): AdminProblem[] {
  const problems: AdminProblem[] = [];
  if (!t.known_to_airhouse) problems.push({ label: "not in Airhouse", tone: "danger" });
  if (t.health_error || t.usage_error) problems.push({ label: "unread", tone: "danger" });
  if (t.compaction?.stalled) problems.push({ label: "compaction stalled", tone: "danger" });
  if (t.health?.tier === "critical") problems.push({ label: "critical", tone: "danger" });
  if (t.health?.tier === "warning") problems.push({ label: "warning", tone: "warn" });
  if (t.queries && t.queries.rejected > 0) {
    problems.push({ label: `${formatCount(t.queries.rejected)} rejected`, tone: "warn" });
  }
  return problems;
}

/**
 * What a data-plane pod's counters say has gone wrong since it started. The
 * counters do not reset, so a tag means "happened at least once on this pod",
 * not "happening now"; the queue and the circuit breaker are the two that are
 * current.
 */
export function podProblems(c: PodCounters): AdminProblem[] {
  const problems: AdminProblem[] = [];
  if (c.circuit_breaker_state.toLowerCase() !== "closed") {
    problems.push({ label: `circuit breaker ${c.circuit_breaker_state}`, tone: "danger" });
  }
  if (c.connections_rejected > 0) {
    problems.push({
      label: `${formatCount(c.connections_rejected)} connections refused`,
      tone: "danger"
    });
  }
  if (c.tenant_connection_refusals) {
    problems.push({
      label: `${formatCount(c.tenant_connection_refusals)} over a tenant's limit`,
      tone: "warn"
    });
  }
  if (c.connections_queued) {
    problems.push({ label: `${formatCount(c.connections_queued)} queued`, tone: "warn" });
  }
  if (c.long_write_lock_waits) {
    problems.push({
      label: `${countOf(c.long_write_lock_waits, "write")} waited over 60 s`,
      tone: "warn"
    });
  }
  if (atInstanceLimit(c)) problems.push({ label: "at instance limit", tone: "warn" });
  return problems;
}

/**
 * Every warm tenant slot is taken and the pod has had to close one tenant's
 * database to open another's. The next tenant to query pays a cold start.
 */
export function atInstanceLimit(c: PodCounters): boolean {
  return (
    c.instances_resident !== null &&
    c.max_instances !== null &&
    c.max_instances > 0 &&
    c.instances_resident >= c.max_instances &&
    (c.instance_evictions ?? 0) > 0
  );
}

export interface SourceNotice {
  id: keyof StatsSources;
  label: string;
  reason: string;
}

const SOURCE_LABEL: Record<keyof StatsSources, string> = {
  health: "File health",
  usage: "Storage and writes",
  runs: "Maintenance runs",
  events: "Files that cannot be merged",
  data_planes: "Data-plane pods"
};

/** The reads that failed. One that is not configured is not a failure. */
export function sourceNotices(sources: StatsSources): SourceNotice[] {
  return (Object.entries(sources) as [keyof StatsSources, StatsSource][])
    .filter(([, source]) => source.state === "unavailable")
    .map(([id, source]) => ({
      id,
      label: SOURCE_LABEL[id],
      reason: source.reason ?? "no answer"
    }));
}

const TIER_TONE: Record<string, AdminKpi["tone"]> = { critical: "danger", warning: "warn" };

/** `stalled` is `null` when the maintenance history was not read: a dash, not "0 stalled". */
function compactionKpi({ stalled, backlog_files }: AirhouseStats["fleet"]): AdminKpi {
  return {
    id: "compaction",
    label: "Compaction",
    value: stalled === null ? null : `${formatCount(stalled)} stalled`,
    quiet: stalled === 0,
    tone: (stalled ?? 0) > 0 ? "danger" : undefined,
    caption: backlog_files === null ? undefined : `${formatCount(backlog_files)} files waiting`,
    info: "Tenants whose newest maintenance run stopped as stalled, or whose last three runs merged nothing while files were waiting. A run that merges nothing still exits 0."
  };
}

/** The numbers the page leads with. `null` is "not measured" and draws as a dash. */
export function statsKpis({ fleet, sources }: AirhouseStats): AdminKpi[] {
  const measured = sources.data_planes.state === "ok";
  return [
    {
      id: "tenants",
      label: "Tenants",
      value: formatCount(fleet.tenants),
      caption: fleet.unread > 0 ? `${formatCount(fleet.unread)} not read` : undefined,
      tone: fleet.unread > 0 ? "danger" : undefined
    },
    {
      id: "health",
      label: "File health",
      value: fleet.tier,
      tone: fleet.tier ? TIER_TONE[fleet.tier] : undefined,
      caption:
        fleet.health_age_secs === null
          ? undefined
          : `scanned ${formatDuration(fleet.health_age_secs * 1000)} ago`,
      info: "The worst tier among the tenants, as Airhouse scores each tenant's files. Airhouse rescans about once a minute."
    },
    {
      id: "stored",
      label: "Stored",
      value: fleet.bytes === null ? null : formatBytes(fleet.bytes),
      caption: fleet.rows === null ? undefined : `${formatCount(fleet.rows)} rows`
    },
    {
      id: "writes",
      label: "Writes, 24 h",
      value: fleet.writes_24h === null ? null : formatCount(fleet.writes_24h),
      info: "Commits to any table in the last 24 hours. Every commit holds its tenant's write lock and adds files for compaction to merge."
    },
    compactionKpi(fleet),
    {
      id: "lock-waits",
      label: "Long lock waits",
      value:
        !measured || fleet.long_write_lock_waits === null
          ? null
          : formatCount(fleet.long_write_lock_waits),
      quiet: fleet.long_write_lock_waits === 0,
      tone: (fleet.long_write_lock_waits ?? 0) > 0 ? "warn" : undefined,
      caption: measured ? "over 60 s, since pod start" : undefined,
      info: "Writes that waited more than a minute for their tenant's write lock. One tenant's writers take turns, so one long transaction delays every other writer. A custom-app function times out after 60 seconds."
    }
  ];
}
