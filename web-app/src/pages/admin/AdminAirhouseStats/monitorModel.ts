import type {
  Finding,
  FleetHistory,
  MonitorOverview,
  TrafficSummary
} from "@/services/api/airhouseMonitor";
import type { AdminKpi } from "../components/AdminKpiStrip";
import { formatCount } from "../utils";
import { formatBytes, formatDuration, formatPercent, formatRate } from "./format";
import { findingPage, type MonitorPageId } from "./monitorPages";

/** Where the failed share of queries starts to read as a problem, and as an emergency. */
export const FAILED_WARN = 0.02;
export const FAILED_DANGER = 0.1;
/** A pod's connections count as near the limit from this share. */
const CONNECTIONS_NEAR = 0.9;
/** The most findings the overview lists before it says how many more there are. */
export const FINDINGS_SHOWN = 10;

export function failedTone(ratio: number | null): AdminKpi["tone"] {
  if (ratio === null) return undefined;
  if (ratio >= FAILED_DANGER) return "danger";
  return ratio >= FAILED_WARN ? "warn" : undefined;
}

/** How many queries the traffic window held, from the rate and the window's length. */
const windowQueries = (t: TrafficSummary): number | null =>
  t.queries_per_min === null ? null : Math.round(t.queries_per_min * t.window_minutes);

/**
 * "+38 GiB in 30 days": the change from the first history point to the last, and the
 * time between them. `undefined` without two points.
 */
export function storedCaption(history: FleetHistory | null): string | undefined {
  const points = history?.points ?? [];
  if (!history || points.length < 2) return undefined;
  const delta = points[points.length - 1].bytes - points[0].bytes;
  const span = Date.parse(points[points.length - 1].t) - Date.parse(points[0].t);
  const unit = history.interval_secs >= 86_400 ? 86_400_000 : 3_600_000;
  const count = Math.round(span / unit);
  const noun = unit === 86_400_000 ? "day" : "hour";
  const sign = delta < 0 ? "-" : "+";
  return `${sign}${formatBytes(delta)} in ${count} ${noun}${count === 1 ? "" : "s"}`;
}

const queriesKpi = (traffic: TrafficSummary | null): AdminKpi => {
  const rate = traffic?.queries_per_min ?? null;
  return {
    id: "queries",
    label: "Queries",
    value: rate === null ? null : `${formatRate(rate)} /min`,
    quiet: rate === 0,
    caption: traffic
      ? `last ${traffic.window_minutes} min · ${formatCount(traffic.queries_active)} running`
      : undefined,
    info: "Queries the data-plane pods finished in the last 5 minutes, per minute, summed over every pod that answered."
  };
};

const failedKpi = (traffic: TrafficSummary | null): AdminKpi => {
  const ratio = traffic?.failed_ratio ?? null;
  const total = traffic ? windowQueries(traffic) : null;
  return {
    id: "failed",
    label: "Failed",
    value: ratio === null ? null : formatPercent(ratio),
    quiet: ratio === 0,
    tone: failedTone(ratio),
    caption: total === null ? undefined : `of ${formatCount(total)} queries`,
    info: "Failed and timed-out queries as a share of all queries in the window. A dash means no query ran in it, not that none failed."
  };
};

const p95Kpi = (traffic: TrafficSummary | null): AdminKpi => ({
  id: "p95",
  label: "p95 latency",
  value: traffic?.p95_ms == null ? null : formatDuration(traffic.p95_ms),
  caption: traffic ? `worst pod, last ${traffic.window_minutes} min` : undefined,
  info: "Percentiles do not add across pods, so this is the slowest pod's p95. Each is the upper edge of the histogram bucket it falls in."
});

/** `38 / 400`, or `38` for a deployment with no connection limit. */
const connectionsValue = (traffic: TrafficSummary): string =>
  traffic.connections_max === null
    ? formatCount(traffic.connections_active)
    : `${formatCount(traffic.connections_active)} / ${formatCount(traffic.connections_max)}`;

const nearConnectionLimit = (traffic: TrafficSummary): boolean =>
  traffic.connections_max !== null &&
  traffic.connections_max > 0 &&
  traffic.connections_active / traffic.connections_max >= CONNECTIONS_NEAR;

const connectionsKpi = (traffic: TrafficSummary | null): AdminKpi => ({
  id: "connections",
  label: "Connections",
  value: traffic ? connectionsValue(traffic) : null,
  tone: traffic && nearConnectionLimit(traffic) ? "warn" : undefined,
  caption:
    traffic && traffic.queries_queued > 0
      ? `${formatCount(traffic.queries_queued)} queued`
      : undefined,
  info: "Open client connections over every pod, of the most they may hold. No limit shows the count alone."
});

const trafficKpis = (traffic: TrafficSummary | null): AdminKpi[] => [
  queriesKpi(traffic),
  failedKpi(traffic),
  p95Kpi(traffic),
  connectionsKpi(traffic)
];

const backlogCaption = (files: number | null): string | undefined =>
  files === null ? undefined : `${formatCount(files)} files waiting`;

/** The caption of a number whose source the quick part of the overview did not ask. */
export const READING_CAPTION = "reading from Airhouse";

/**
 * The six numbers the overview leads with. `null` is "not measured" and draws as a dash.
 * The two the tenants' totals fill are marked loading while that read is still out.
 */
export function overviewKpis(overview: MonitorOverview): AdminKpi[] {
  const { fleet } = overview;
  const stalled = fleet.stalled_tenants;
  const reading = overview.sources.fleet.state === "pending";
  return [
    ...trafficKpis(overview.traffic),
    {
      id: "stored",
      label: "Stored",
      value: fleet.bytes === null ? null : formatBytes(fleet.bytes),
      loading: reading,
      caption: reading ? READING_CAPTION : storedCaption(overview.history),
      info: "Bytes the tenants hold in object storage, from Airhouse's last scan. The change is the first and last daily snapshot."
    },
    {
      id: "compaction",
      label: "Compaction",
      value: stalled === null ? null : `${formatCount(stalled)} stalled`,
      quiet: stalled === 0,
      tone: (stalled ?? 0) > 0 ? "danger" : undefined,
      loading: reading,
      caption: reading ? READING_CAPTION : backlogCaption(fleet.backlog_files),
      info: "Tenants whose newest maintenance run stopped as stalled, or whose last three runs merged nothing while files were waiting. A run that merges nothing still exits 0."
    }
  ];
}

/** The findings the overview lists, and how many it left out. */
export function attentionRows(
  findings: Finding[],
  limit = FINDINGS_SHOWN
): { rows: Finding[]; more: number } {
  return { rows: findings.slice(0, limit), more: Math.max(findings.length - limit, 0) };
}

export interface NavCount {
  count: number;
  tone: "warn" | "danger";
}

/**
 * The count beside a page in the nav: the findings that point at it, in the tone of the
 * worst of them. A page nothing points at has no entry.
 */
export function navCounts(findings: Finding[]): Partial<Record<MonitorPageId, NavCount>> {
  const counts: Partial<Record<MonitorPageId, NavCount>> = {};
  for (const finding of findings) {
    const page = findingPage(finding.target);
    const seen = counts[page];
    counts[page] = {
      count: (seen?.count ?? 0) + 1,
      tone: seen?.tone === "danger" || finding.severity === "danger" ? "danger" : "warn"
    };
  }
  return counts;
}
