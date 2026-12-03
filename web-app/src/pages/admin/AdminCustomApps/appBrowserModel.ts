import type { CustomApp } from "@/types/apps";
import { type AppStatus, needsAttention, statusRank } from "./appStatus";

/**
 * What the column browser shows, as data — no React, no routing.
 *
 * The browser's three tiers are the registry's real shape: org → app → console page. The
 * first is the server's per-org counts (`GET /customer-apps/orgs`) rolled up here with
 * fleet health (`orgRollups`); the second is the scope's pages, ordered by the server. It
 * used to be derived from the whole registry, walked page by page before the first
 * paint. The column is keyed and labelled by org slug —
 * which is what `AppIdentity`, every URL and every `oxyc` command already call an app's
 * org, so it is the vocabulary an operator reads everywhere else on this surface.
 *
 * ## Ordering is alphabetical, and that is a deliberate break
 *
 * Everything else here orders worst-first (`byAttention`), and these columns do not.
 * Fleet health repolls every minute: a worst-first column re-sorts under an operator who
 * is arrowing through it, so the row you were about to press moves on a timer. A column
 * is navigated; a table is read. Nothing is lost by sorting it for navigation — every
 * row still carries its status, an org row carries how many of its apps need a person,
 * `FleetStrip` states the deployment-wide fact above everything, and the detail pane's
 * table is still worst-first. "What is worst?" is the table's question; "where is X?" is
 * the column's.
 */

/** Which apps the Apps column shows: every one, or one org's. */
export type BrowserScope = { kind: "all" } | { kind: "org"; orgSlug: string };

/**
 * How a row in the Apps tier is identified: `org/slug`, the same key
 * `useAdminAppRegistry` resolves the route with and the same pair that appears in a URL
 * and in an `oxyc` command. Not the uuid — a column's identity should be the thing an
 * operator can read back off the screen.
 */
export const appKey = (app: Pick<CustomApp, "org_slug" | "slug">): string =>
  `${app.org_slug}/${app.slug}`;

/** The worst thing true of a set of apps, for a row that stands for the set. */
export interface AppsRollup {
  appCount: number;
  /** How many need a person, by the same `needsAttention` the fleet ranks on. */
  attention: number;
  /**
   * The worst status among them, by `statusRank`, or `null` when the worst thing about
   * the set is that something in it is unmeasured — and when the set is empty.
   *
   * Both read as "unknown" on screen, which is the honest answer to both: `null` is
   * never a quiet all-clear, the same rule `statusOf` keeps.
   */
  worst: AppStatus | null;
}

export interface OrgRow extends AppsRollup {
  orgSlug: string;
}

/** The server's per-org counts (`GET /customer-apps/orgs`), as the rollup reads them. */
export interface AppOrgCount {
  org_slug: string;
  app_count: number;
  published_count: number;
}

/**
 * The Organizations tier without the registry: one row per org from the server's
 * counts, each rolled up from the fleet-health rows filed under it.
 *
 * The same facts `orgRows` states, from different inputs. Health covers published apps
 * only, so the two kinds of app it cannot speak for enter the ranking as what they are:
 * a draft as `draft`, and a published app health did not report on as unknown (`null`)
 * — never as healthy, the rule `statusOf` keeps.
 */
export function orgRollups(
  orgs: readonly AppOrgCount[],
  health: ReadonlyMap<string, { org_slug: string; health: AppStatus }> | undefined
): { rows: OrgRow[]; all: AppsRollup } {
  const measured = new Map<string, AppStatus[]>();
  for (const row of health?.values() ?? []) {
    const bucket = measured.get(row.org_slug);
    if (bucket) bucket.push(row.health);
    else measured.set(row.org_slug, [row.health]);
  }
  const statusesOf = (org: AppOrgCount): (AppStatus | null)[] => {
    const known = measured.get(org.org_slug) ?? [];
    const statuses: (AppStatus | null)[] = [...known];
    if (org.published_count > known.length) statuses.push(null);
    if (org.app_count > org.published_count) statuses.push("draft");
    return statuses;
  };
  const fold = (appCount: number, statuses: (AppStatus | null)[]): AppsRollup => {
    let worst: AppStatus | null = null;
    let worstRank = Number.POSITIVE_INFINITY;
    for (const status of statuses) {
      const rank = statusRank(status);
      if (rank < worstRank) {
        worstRank = rank;
        worst = status;
      }
    }
    return { appCount, attention: statuses.filter(needsAttention).length, worst };
  };
  const rows = orgs
    .map((org) => ({ orgSlug: org.org_slug, ...fold(org.app_count, statusesOf(org)) }))
    .sort((a, b) => a.orgSlug.localeCompare(b.orgSlug));
  const all = fold(
    orgs.reduce((n, o) => n + o.app_count, 0),
    orgs.flatMap(statusesOf)
  );
  return { rows, all };
}

/**
 * The scope the browser is in.
 *
 * An app decides it when there is one — the org column follows the app rather than
 * holding a stale selection beside it. `?org=` only means anything with no app selected,
 * and an org nothing is filed under is ignored rather than shown as an empty column: a
 * stale link lands on All apps instead of on a tier that cannot exist.
 */
export function scopeFrom(
  selectedApp: CustomApp | null,
  orgParam: string | null,
  orgs: readonly Pick<OrgRow, "orgSlug">[]
): BrowserScope {
  if (selectedApp) return { kind: "org", orgSlug: selectedApp.org_slug };
  if (orgParam && orgs.some((o) => o.orgSlug === orgParam)) {
    return { kind: "org", orgSlug: orgParam };
  }
  return { kind: "all" };
}

// The column keyboard's type-ahead moved to the kit with the column browser.
export { TYPE_AHEAD_MS, typeAheadTarget } from "@/pages/admin/components/ColumnBrowser/typeAhead";
