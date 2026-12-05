import type { MonitorTenant, MonitorTenantDetail } from "@/services/api/airhouseMonitor";
import type { AdminKpi } from "../components/AdminKpiStrip";
import { formatCount } from "../utils";
import { formatBytes, formatDuration, shortDuration, sourceReason } from "./format";
import { LONG_LOCK_MS } from "./tenantsModel";

/**
 * The six numbers a tenant's page leads with. `null` is "not measured": a tenant the
 * pods have not served has no query numbers, which is not the same as zero queries.
 */
export function tenantKpis(detail: MonitorTenantDetail): AdminKpi[] {
  return [...storageKpis(detail), ...trafficKpis(detail)];
}

function storageKpis({ tenant: t }: MonitorTenantDetail): AdminKpi[] {
  return [
    {
      id: "stored",
      label: "Stored",
      value: t.storage ? formatBytes(t.storage.bytes) : null,
      caption: t.storage
        ? `${formatCount(t.storage.rows)} rows in ${formatCount(t.storage.tables)} tables`
        : undefined,
      info: "Bytes in object storage, from Airhouse's last scan of this tenant."
    },
    {
      id: "waiting",
      label: "Files waiting",
      value: t.compaction ? formatCount(t.compaction.backlog_files) : null,
      quiet: t.compaction?.backlog_files === 0,
      tone: t.maintenance?.stalled ? "danger" : undefined,
      caption: t.maintenance?.stalled ? "compaction stalled" : undefined,
      info: "Small files compaction has not yet merged into larger ones. Many of them slow every query."
    }
  ];
}

function trafficKpis({ tenant: t, sources }: MonitorTenantDetail): AdminKpi[] {
  const unserved = sources.pods.state === "ok" ? undefined : "pods not read";
  return [
    {
      id: "queries",
      label: "Queries 1 h",
      value: t.traffic ? formatCount(t.traffic.queries_1h) : null,
      quiet: t.traffic?.queries_1h === 0,
      caption: unserved,
      info: "Queries the pods served for this tenant in the last hour. A tenant no pod has served has none to count."
    },
    {
      id: "p95",
      label: "p95",
      value: t.traffic?.p95_ms == null ? null : formatDuration(t.traffic.p95_ms),
      caption: unserved ?? "worst pod, last hour"
    },
    {
      id: "writes",
      label: "Writes 24 h",
      value: t.writes_24h === null ? null : formatCount(t.writes_24h),
      info: "Commits to any table in the last 24 hours. Each one takes the tenant's write lock and adds files for compaction to merge."
    },
    lockKpi(t, unserved)
  ];
}

/** Whether a writer holds the tenant's write lock now, for how long, and who waits. */
function lockKpi(t: MonitorTenant, unserved: string | undefined): AdminKpi {
  const held = t.traffic?.write_lock_held_ms ?? null;
  const waiting = t.traffic?.writes_waiting ?? 0;
  const long = held !== null && held >= LONG_LOCK_MS;
  return {
    id: "lock",
    label: "Write lock",
    value: held === null ? (t.traffic ? "free" : null) : `held ${shortDuration(held)}`,
    quiet: held === null,
    tone: long ? (waiting > 0 ? "danger" : "warn") : undefined,
    caption: waiting > 0 ? `${formatCount(waiting)} writers waiting` : unserved,
    info: "One writer at a time commits to a tenant. A transaction that keeps the lock for minutes holds back every other write to this tenant."
  };
}

/** Why Airhouse flags the tenant, in sentences: what could not be read, then its reasons. */
export function tenantReasonLines({
  tenant: t,
  sources
}: Pick<MonitorTenantDetail, "tenant" | "sources">): string[] {
  const lines: string[] = [];
  if (t.known_to_airhouse === false) {
    lines.push("Oxy has this tenant and Airhouse does not list it.");
  } else if (t.known_to_airhouse === null) {
    lines.push(`This tenant could not be read from Airhouse. ${sourceReason(sources.fleet)}`);
  }
  if (t.health_error) lines.push(`File health not read: ${t.health_error}`);
  if (t.usage_error) lines.push(`Storage not read: ${t.usage_error}`);
  return [...lines, ...t.reasons];
}
