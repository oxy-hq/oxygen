import type { MonitorTenant } from "@/services/api/airhouseMonitor";
import type { AdminProblem } from "../components/AdminToneTag";
import { countOf, formatCount, relativeTime } from "../utils";
import { shortDuration } from "./format";

/** A tenant that holds its write lock this long is worth a tag. */
export const LONG_LOCK_MS = 60_000;

export const SORT_KEYS = ["stored", "waiting", "queries", "p95"] as const;
export type SortKey = (typeof SORT_KEYS)[number];

export function parseSort(value: string | null): SortKey | null {
  return SORT_KEYS.find((key) => key === value) ?? null;
}

export type TenantColumnId =
  | "tenant"
  | "attention"
  | "stored"
  | "waiting"
  | "merge"
  | "queries"
  | "failed"
  | "p95"
  | "writes";

export interface TenantColumn {
  id: TenantColumnId;
  label: string;
  align: "left" | "right";
  /** The grid track: the name takes what is left; the tags and numbers fit their content. */
  track: string;
  sort?: SortKey;
  info?: string;
}

const COLUMNS: TenantColumn[] = [
  { id: "tenant", label: "Tenant", align: "left", track: "minmax(9rem,1fr)" },
  { id: "attention", label: "Needs attention", align: "left", track: "minmax(10rem,auto)" },
  { id: "stored", label: "Stored", align: "right", track: "auto", sort: "stored" },
  {
    id: "waiting",
    label: "Waiting",
    align: "right",
    track: "auto",
    sort: "waiting",
    info: "Files waiting for compaction."
  },
  { id: "merge", label: "Last merge", align: "left", track: "auto" },
  {
    id: "queries",
    label: "Queries 1 h",
    align: "right",
    track: "auto",
    sort: "queries",
    info: "Queries the pods served for this tenant in the last hour, from each pod's own counters."
  },
  {
    id: "failed",
    label: "Failed 1 h",
    align: "right",
    track: "auto",
    info: "Failed and timed-out queries in the last hour."
  },
  {
    id: "p95",
    label: "p95",
    align: "right",
    track: "auto",
    sort: "p95",
    info: "The slowest pod's p95 for this tenant over the last hour."
  },
  { id: "writes", label: "Writes 24 h", align: "right", track: "auto" }
];

const TRAFFIC: TenantColumnId[] = ["queries", "failed", "p95"];

/**
 * The columns to draw. The three that come from the data-plane pods are absent when the
 * pods were not read: a dash on every row says the same thing a hundred times, and the
 * page says it once above the table.
 */
export function tenantColumns(podsRead: boolean): TenantColumn[] {
  return COLUMNS.filter((c) => podsRead || !TRAFFIC.includes(c.id));
}

export const gridTemplate = (columns: TenantColumn[]): string =>
  columns.map((c) => c.track).join(" ");

/** Matches the workspace, the org or the tenant id, ignoring case and surrounding space. */
export function filterTenants(tenants: MonitorTenant[], q: string): MonitorTenant[] {
  const needle = q.trim().toLowerCase();
  if (!needle) return tenants;
  return tenants.filter((t) =>
    [t.workspace_name, t.org_name, t.tenant_id].some((field) =>
      field?.toLowerCase().includes(needle)
    )
  );
}

const SORT_VALUE: Record<SortKey, (t: MonitorTenant) => number | null> = {
  stored: (t) => t.storage?.bytes ?? null,
  waiting: (t) => t.compaction?.backlog_files ?? null,
  queries: (t) => t.traffic?.queries_1h ?? null,
  p95: (t) => t.traffic?.p95_ms ?? null
};

/** Largest first, tenants with no value last, ties in the server's order. */
export function sortTenants(tenants: MonitorTenant[], sort: SortKey | null): MonitorTenant[] {
  if (!sort) return tenants;
  const value = SORT_VALUE[sort];
  return tenants.slice().sort((a, b) => {
    const x = value(a);
    const y = value(b);
    if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
    return y - x;
  });
}

/** "12 tenants", or "3 of 12 tenants" under a filter. */
export function tenantCount(shown: number, total: number): string {
  return shown === total
    ? countOf(total, "tenant")
    : `${formatCount(shown)} of ${countOf(total, "tenant")}`;
}

/**
 * What the page says when the server cut the list. The filter and the sort run in the
 * browser, so they reach only the rows that came.
 */
export function cutNote(shown: number, total: number): string {
  return `The first ${formatCount(shown)} of ${countOf(total, "tenant")}, worst first. The filter and the sort reach only these.`;
}

/** The tag for a write lock held long enough to matter, or none. */
function lockProblem(t: MonitorTenant): AdminProblem | null {
  const held = t.traffic?.write_lock_held_ms ?? null;
  if (held === null || held < LONG_LOCK_MS) return null;
  const waiting = (t.traffic?.writes_waiting ?? 0) > 0;
  return { label: `lock held ${shortDuration(held)}`, tone: waiting ? "danger" : "warn" };
}

/** Tags for what Airhouse or Oxy could not say about the tenant. */
function unreadProblems(t: MonitorTenant): AdminProblem[] {
  const problems: AdminProblem[] = [];
  if (t.known_to_airhouse === false) problems.push({ label: "not in Airhouse", tone: "danger" });
  if (t.health_error || t.usage_error) problems.push({ label: "not read", tone: "danger" });
  return problems;
}

const TIER_PROBLEM: Record<string, AdminProblem> = {
  critical: { label: "critical", tone: "danger" },
  warning: { label: "warning", tone: "warn" }
};

/**
 * What is wrong with a tenant, worst first. Empty for a tenant that is fine: a healthy
 * tier is the default and gets no tag.
 */
export function tenantProblems(t: MonitorTenant): AdminProblem[] {
  const rejected = t.traffic?.rejected_1h ?? 0;
  return [
    ...unreadProblems(t),
    ...(t.maintenance?.stalled ? [{ label: "compaction stalled", tone: "danger" } as const] : []),
    ...[lockProblem(t), TIER_PROBLEM[t.tier ?? ""]].filter((p): p is AdminProblem => !!p),
    ...(rejected > 0 ? [{ label: `${formatCount(rejected)} rejected`, tone: "warn" } as const] : [])
  ];
}

/** When compaction last merged a file, as the table's cell reads. */
export function lastMerge(m: MonitorTenant["maintenance"]): string {
  if (!m) return "—";
  return m.last_merged_at
    ? relativeTime(m.last_merged_at)
    : `none in ${countOf(m.runs_seen, "run")}`;
}

/** The workspace and org lines of a tenant's name cell. The id stands in when Oxy has no workspace. */
export function tenantLabel(t: MonitorTenant): {
  primary: string;
  secondary: string | null;
  mono: boolean;
} {
  if (!t.workspace_name) return { primary: t.tenant_id, secondary: t.org_name, mono: true };
  return { primary: t.workspace_name, secondary: t.org_name, mono: false };
}
