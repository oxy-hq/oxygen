import ROUTES from "@/libs/utils/routes";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import type { AdminProblem } from "../components/AdminToneTag";
import { SEVERITY_ORDER, severityOf } from "./severity";

/**
 * The Airhouse browser's derived state, kept pure so the rules are tested rather than
 * screenshotted. Three tiers: organizations, then the selected org's workspaces (a
 * warehouse is one per workspace), then whatever is selected.
 */

/** The key for workspaces whose org the fleet query could not name. */
export const NO_ORG = "__no_org__";

export function orgKey(row: AirhouseFleetRow): string {
  return row.org_id ?? NO_ORG;
}

export function isProvisioned(row: AirhouseFleetRow): boolean {
  return row.status !== "none";
}

/**
 * The single worst thing about one warehouse, or `null` when it can serve a query.
 *
 * The words are `severity.ts`'s, shortened to fit a column: a tenant with no usable
 * service account reads as provisioned everywhere else and fails on first use, so it is
 * the loud one; a non-`active` status says its own status.
 */
export function workspaceProblem(row: AirhouseFleetRow): AdminProblem | null {
  if (!isProvisioned(row)) return null;
  const severity = severityOf(row);
  if (severity === "broken") return { label: "no account", tone: "danger" };
  if (severity === "degraded") return { label: row.status, tone: "warn" };
  return null;
}

/** Does the filter box's text match this workspace: its name, org, tenant or bucket. */
export function matchesQuery(row: AirhouseFleetRow, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    row.workspace_name.toLowerCase().includes(q) ||
    row.org_name.toLowerCase().includes(q) ||
    row.tenant_id.toLowerCase().includes(q) ||
    row.bucket.toLowerCase().includes(q)
  );
}

/** One organization as the first tier sees it: its workspaces, and how many have a warehouse. */
export interface AirhouseOrg {
  /** `org_id`, or `NO_ORG`. */
  key: string;
  orgId: string | null;
  name: string;
  workspaces: AirhouseFleetRow[];
  provisioned: number;
}

const byWorkspaceName = (a: AirhouseFleetRow, b: AirhouseFleetRow) =>
  a.workspace_name.localeCompare(b.workspace_name, undefined, { sensitivity: "base" });

/** The fleet folded by org, each org's workspaces alphabetical. Unordered. */
export function groupByOrg(rows: readonly AirhouseFleetRow[]): AirhouseOrg[] {
  const byKey = new Map<string, AirhouseOrg>();
  for (const row of rows) {
    const key = orgKey(row);
    let org = byKey.get(key);
    if (!org) {
      org = {
        key,
        orgId: row.org_id,
        name: row.org_name || "No organization",
        workspaces: [],
        provisioned: 0
      };
      byKey.set(key, org);
    }
    org.workspaces.push(row);
    if (isProvisioned(row)) org.provisioned += 1;
  }
  for (const org of byKey.values()) org.workspaces.sort(byWorkspaceName);
  return [...byKey.values()];
}

/**
 * The worst problem across an org's warehouses, named once, with how many share it.
 *
 * "2 no account" rather than "no account": an org row stands for several warehouses, and
 * the number is what tells an operator whether to open one or to suspect the platform.
 */
export function orgProblem(org: AirhouseOrg): AdminProblem | null {
  const problems = org.workspaces
    .map((w) => ({ w, problem: workspaceProblem(w) }))
    .filter((p): p is { w: AirhouseFleetRow; problem: AdminProblem } => p.problem !== null);
  if (problems.length === 0) return null;
  const rank = (w: AirhouseFleetRow) => SEVERITY_ORDER.indexOf(severityOf(w));
  const worstRank = Math.min(...problems.map((p) => rank(p.w)));
  // Counted within the worst severity only: "3 no account" must mean three warehouses
  // without a service account, not one of those and two merely suspended.
  const sharing = problems.filter((p) => rank(p.w) === worstRank);
  const { problem } = sharing[0];
  return sharing.length === 1
    ? problem
    : { label: `${sharing.length} ${problem.label}`, tone: problem.tone };
}

export const PROVISIONED_GROUP = "With a warehouse";
export const UNPROVISIONED_GROUP = "No warehouse";

/**
 * The Organizations tier: orgs with a warehouse first, then the ones without, each
 * group alphabetical. An org is listed when any of its workspaces matches the filter.
 *
 * **Alphabetical, not worst-first.** A column browser is for finding a name, and
 * type-ahead only works in the order the name implies. "Which is worst" is the
 * overview's question, answered by its severity sort and by the toned word on each row.
 */
export function orgsInOrder(
  rows: readonly AirhouseFleetRow[],
  query: string
): { org: AirhouseOrg; group: string }[] {
  const byName = (a: AirhouseOrg, b: AirhouseOrg) =>
    a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
  // Matched on any workspace, counted over all of them: an org's group, count and tag
  // must not change because of what was typed into the filter.
  const matching = new Set(rows.filter((r) => matchesQuery(r, query)).map(orgKey));
  const orgs = groupByOrg(rows)
    .filter((o) => matching.has(o.key))
    .sort(byName);
  return [
    ...orgs.filter((o) => o.provisioned > 0).map((org) => ({ org, group: PROVISIONED_GROUP })),
    ...orgs.filter((o) => o.provisioned === 0).map((org) => ({ org, group: UNPROVISIONED_GROUP }))
  ];
}

/**
 * The Workspaces tier: the org's warehouses, then its workspaces without one.
 *
 * Not filtered by the query: the org was listed because something in it matched, and
 * hiding its siblings would make "how many workspaces does acme have" depend on what was
 * typed into a box.
 */
export function workspacesInOrder(org: AirhouseOrg): { row: AirhouseFleetRow; group: string }[] {
  return [
    ...org.workspaces.filter(isProvisioned).map((row) => ({ row, group: PROVISIONED_GROUP })),
    ...org.workspaces
      .filter((r) => !isProvisioned(r))
      .map((row) => ({ row, group: UNPROVISIONED_GROUP }))
  ];
}

export interface AirhouseSummary {
  provisioned: number;
  total: number;
  broken: number;
  degraded: number;
  /** Provisioned warehouses that cannot serve as they should: broken plus degraded. */
  attention: number;
  unprovisioned: number;
}

export function fleetSummary(rows: readonly AirhouseFleetRow[]): AirhouseSummary {
  const provisioned = rows.filter(isProvisioned);
  const broken = provisioned.filter((r) => severityOf(r) === "broken").length;
  const degraded = provisioned.filter((r) => severityOf(r) === "degraded").length;
  return {
    provisioned: provisioned.length,
    total: rows.length,
    broken,
    degraded,
    attention: broken + degraded,
    unprovisioned: rows.length - provisioned.length
  };
}

/** The URL for a selection. `null` clears a level; `q` is carried, never dropped. */
export function airhouseHref(org: string | null, workspace: string | null, query: string): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (org) params.set("org", org);
  if (org && workspace) params.set("ws", workspace);
  const qs = params.toString();
  return qs ? `${ROUTES.ADMIN.AIRHOUSE}?${qs}` : ROUTES.ADMIN.AIRHOUSE;
}

export interface AirhousePathSegment {
  label: string;
  to?: string;
}

/** The path bar: All warehouses › org › workspace, the last one not a link. */
export function airhousePath(
  org: AirhouseOrg | null,
  workspace: AirhouseFleetRow | null,
  query: string
): AirhousePathSegment[] {
  const segments: AirhousePathSegment[] = [{ label: "All warehouses" }];
  if (!org) return segments;
  segments[0].to = airhouseHref(null, null, query);
  segments.push({ label: org.name });
  if (!workspace) return segments;
  segments[1].to = airhouseHref(org.key, null, query);
  segments.push({ label: workspace.workspace_name });
  return segments;
}
