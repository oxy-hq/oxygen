import ROUTES from "@/libs/utils/routes";
import type { FleetRow } from "@/services/api/adminObservability";
import type { AdminProblem } from "../components/AdminToneTag";
import { type FleetSummary, isCostJump, matchesQuery } from "./fleetSummary";
import { money } from "./format";

/**
 * The Observability browser's derived state, kept pure so the rules are tested rather
 * than screenshotted. Three tiers: organizations, then the selected org's console pages,
 * then the page.
 */

/** One page of an org's console. Each holds the reads its own panels need, and no more. */
export type ObsPageId = "cost" | "resources" | "apps";

export const OBS_PAGES: readonly { id: ObsPageId; label: string }[] = [
  { id: "cost", label: "Cost" },
  { id: "resources", label: "Resources" },
  { id: "apps", label: "Apps" }
];

/** The page a bare `/orgs/:orgId` opens on: the one the fleet list ranks by. */
export const DEFAULT_PAGE: ObsPageId = "cost";

/**
 * The page the URL names. No segment is the default page, so every link minted before the
 * console had pages still lands on what it showed first; a segment the console does not
 * have is `null`, which the pane says rather than quietly showing another page.
 */
export function pageFrom(segment: string | undefined): ObsPageId | null {
  if (segment === undefined || segment === "") return DEFAULT_PAGE;
  return OBS_PAGES.some((p) => p.id === segment) ? (segment as ObsPageId) : null;
}

export const ACTIVE_GROUP = "By cost to serve";
export const IDLE_GROUP = "Idle";

export interface OrgColumnRow {
  row: FleetRow;
  group: typeof ACTIVE_GROUP | typeof IDLE_GROUP;
  /** What the row ends with: its cost, toned only when it more than doubled. */
  trailing: { text: string; problem: AdminProblem | null };
}

/**
 * The Organizations tier: the active orgs in cost-to-serve order, then the idle ones
 * under their own heading, alphabetical.
 *
 * **Cost order, not alphabetical** — unlike the OLTP and custom-app browsers, where a
 * column is for finding a name. This surface is opened to answer "who costs most"
 * (`web-app/PRODUCT.md`), so the column keeps the ranking's order; type-ahead still finds
 * a name in any order. Idle orgs have no cost to rank by, so they sort by name.
 *
 * **One trailing signal, the browsers' rule.** Every active row ends with its cost, which
 * is quiet; it is toned only when it more than doubled on a figure big enough to matter
 * (`isCostJump`), the one thing on this surface worth colour. Idle rows end in nothing:
 * their heading already said it.
 */
export function orgColumnRows(summary: FleetSummary, query: string): OrgColumnRow[] {
  const active = summary.ranked
    .filter((o) => matchesQuery(o.row, query))
    .map(
      (o): OrgColumnRow => ({
        row: o.row,
        group: ACTIVE_GROUP,
        trailing: {
          text: money(o.row.cost_to_serve_usd),
          problem: isCostJump(o) ? { label: money(o.row.cost_to_serve_usd), tone: "warn" } : null
        }
      })
    );
  const idle = summary.idle
    .filter((r) => matchesQuery(r, query))
    .map(
      (row): OrgColumnRow => ({ row, group: IDLE_GROUP, trailing: { text: "", problem: null } })
    );
  return [...active, ...idle];
}

/** What every link on the surface carries: the window and the filter. */
export interface ObsView {
  days: number;
  query: string;
}

/**
 * The URL for a selection. `null` org is the fleet. The default page is spelled as the
 * bare org path, so the link an operator pastes is the one every older link already is.
 * The window and the filter are carried, never dropped.
 */
export function obsHref(orgId: string | null, page: ObsPageId | null, view: ObsView): string {
  const params = new URLSearchParams();
  params.set("days", String(view.days));
  if (view.query) params.set("q", view.query);
  if (!orgId) return `${ROUTES.ADMIN.OBSERVABILITY}?${params}`;
  const base = ROUTES.ADMIN.OBSERVABILITY_ORG(orgId);
  const path = page && page !== DEFAULT_PAGE ? `${base}/${page}` : base;
  return `${path}?${params}`;
}

export interface ObsPathSegment {
  label: string;
  to?: string;
}

/** The path bar: All organizations › org › page, the last one not a link. */
export function obsPath(
  org: { id: string; name: string } | null,
  page: ObsPageId | null,
  view: ObsView
): ObsPathSegment[] {
  const trail: ObsPathSegment[] = [{ label: "All organizations", to: obsHref(null, null, view) }];
  if (org) {
    trail.push({ label: org.name, to: obsHref(org.id, DEFAULT_PAGE, view) });
    const named = OBS_PAGES.find((p) => p.id === page);
    if (named) trail.push({ label: named.label });
  }
  return trail.map((segment, i) => (i === trail.length - 1 ? { label: segment.label } : segment));
}
