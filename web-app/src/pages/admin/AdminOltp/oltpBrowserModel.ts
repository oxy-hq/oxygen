import ROUTES from "@/libs/utils/routes";
import type { OltpTenantRow } from "@/services/api/oltp";
import type { AdminTone } from "../components/adminTone";

/**
 * The OLTP browser's derived state, kept pure so the rules are tested rather than
 * screenshotted. Three tiers: organizations, then the selected org's database and its
 * schemas, then whatever is selected.
 */

/** What a tenant's one trailing signal says, when it says anything. */
export interface TenantProblem {
  label: string;
  tone: Extract<AdminTone, "warn" | "danger">;
  /** What a one-word label means, for a screen reader and the hover. */
  detail?: string;
}

/**
 * The single worst thing about a tenant, or `null` when it is serving as it should.
 *
 * **One, not all of them.** A column row has room for one word, and the worst problem is
 * the one an operator fixes first; the detail pane lists everything. Order is by what
 * breaks the most: a `failed` tenant serves nothing, a missing analyst breaks every
 * `postgres_managed` query, drift is a platform schema that is behind but still serving,
 * and `pending_delete` is on its way out on purpose.
 */
export function tenantProblem(row: OltpTenantRow): TenantProblem | null {
  if (row.status === "none") return null;
  if (row.status === "failed") return { label: "failed", tone: "danger" };
  if (row.status === "pending_delete") return { label: "deleting", tone: "warn" };
  if (!row.analyst_ready) {
    return { label: "no analyst", tone: "danger", detail: "read-only analyst role not minted" };
  }
  if (row.platform_drift) {
    return { label: "drift", tone: "warn", detail: "platform schema behind the expected version" };
  }
  if (row.status !== "active") return { label: row.status, tone: "warn" };
  return null;
}

/** Whether a tenant counts toward "needs attention": a real problem on a live database. */
export function needsAttention(row: OltpTenantRow): boolean {
  // A `pending_delete` row is on its way out, so counting it inflates a number an
  // operator chases to zero. Its problem is still drawn on its row.
  return row.status !== "pending_delete" && tenantProblem(row) !== null;
}

export function isProvisioned(row: OltpTenantRow): boolean {
  return row.status !== "none";
}

/** Does the filter box's text match this tenant: its name, database, provider or a schema. */
export function matchesQuery(row: OltpTenantRow, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    row.org_name.toLowerCase().includes(q) ||
    row.database.toLowerCase().includes(q) ||
    row.provider.toLowerCase().includes(q) ||
    row.schemas.some((s) => s.schema.toLowerCase().includes(q))
  );
}

export const PROVISIONED_GROUP = "Provisioned";
export const UNPROVISIONED_GROUP = "No database";

/**
 * The Organizations tier: provisioned tenants first, then the orgs with no database,
 * each group alphabetical.
 *
 * **Alphabetical, not worst-first.** A column browser is for finding a name, and
 * type-ahead only works when the order is the one the name implies; "which is worst" is
 * the overview's question, answered by its counts and by the toned word on each row.
 * The split stays because the two groups want different things from an operator — a
 * look, or a Provision.
 */
export function orgsInOrder(
  rows: readonly OltpTenantRow[],
  query: string
): { row: OltpTenantRow; group: string }[] {
  const byName = (a: OltpTenantRow, b: OltpTenantRow) =>
    a.org_name.localeCompare(b.org_name, undefined, { sensitivity: "base" });
  const matched = rows.filter((r) => matchesQuery(r, query));
  return [
    ...matched
      .filter(isProvisioned)
      .sort(byName)
      .map((row) => ({ row, group: PROVISIONED_GROUP })),
    ...matched
      .filter((r) => !isProvisioned(r))
      .sort(byName)
      .map((row) => ({ row, group: UNPROVISIONED_GROUP }))
  ];
}

export interface FleetSummary {
  provisioned: number;
  total: number;
  schemaCount: number;
  attention: number;
  unprovisioned: number;
}

export function fleetSummary(rows: readonly OltpTenantRow[]): FleetSummary {
  const provisioned = rows.filter(isProvisioned);
  return {
    provisioned: provisioned.length,
    total: rows.length,
    schemaCount: provisioned.reduce((n, r) => n + r.schemas.length, 0),
    attention: provisioned.filter(needsAttention).length,
    unprovisioned: rows.length - provisioned.length
  };
}

/** The id of the row that stands for the whole database in the Schemas tier. */
export const DATABASE_ROW = "__database__";

/** The URL for a selection. `null` clears a level; `q` is carried, never dropped. */
export function oltpHref(org: string | null, schema: string | null, query: string): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (org) params.set("org", org);
  if (org && schema) params.set("schema", schema);
  const qs = params.toString();
  return qs ? `${ROUTES.ADMIN.OLTP}?${qs}` : ROUTES.ADMIN.OLTP;
}

export interface OltpPathSegment {
  label: string;
  to?: string;
}

/** The path bar: All databases › org › schema, the last one not a link. */
export function oltpPath(
  org: OltpTenantRow | null,
  schema: string | null,
  query: string
): OltpPathSegment[] {
  const segments: OltpPathSegment[] = [{ label: "All databases" }];
  if (!org) return segments;
  segments[0].to = oltpHref(null, null, query);
  segments.push({ label: org.org_name });
  if (!schema) return segments;
  segments[1].to = oltpHref(org.org_id, null, query);
  segments.push({ label: schema });
  return segments;
}
