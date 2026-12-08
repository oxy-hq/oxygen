import ROUTES from "@/libs/utils/routes";
import type { CatalogEntry, CatalogInstallRow, CatalogOrgRef } from "@/services/api/catalog";

/**
 * The Catalog page's derived state, kept pure so the rules are tested rather than
 * screenshotted: an app's orgs (installed, then the ones a default app has not reached),
 * what a `?install=` link names, the summary line and the breadcrumb.
 */

/** Why a default app is not in an org yet, in the words a column row has room for. */
export const NOT_INSTALLED_REASON: Record<CatalogOrgRef["reason"], string> = {
  pending: "next sweep",
  no_workspace: "no workspace",
  slug_taken: "slug taken"
};

/** Does the filter box's text match this app: its name, slug, publisher, or an org it touches. */
export function matchesQuery(entry: CatalogEntry, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return (
    entry.name.toLowerCase().includes(q) ||
    entry.slug.toLowerCase().includes(q) ||
    entry.publisher_org_slug.toLowerCase().includes(q) ||
    entry.installs.some((i) => i.org_slug.toLowerCase().includes(q)) ||
    entry.not_installed.some((o) => o.org_slug.toLowerCase().includes(q))
  );
}

const byText = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" });

/** The row that stands for the whole app in the Installs tier. */
export const APP_ROW = "__app__";

const PENDING_PREFIX = "pending:";

/** The Installs tier's id for an org the app has not reached. */
export function pendingId(orgId: string): string {
  return `${PENDING_PREFIX}${orgId}`;
}

export const INSTALLED_GROUP = "Installed";
export const NOT_INSTALLED_GROUP = "Not installed";

export type InstallsTierRow =
  | { kind: "install"; id: string; install: CatalogInstallRow; group: string }
  | { kind: "pending"; id: string; org: CatalogOrgRef; group: string };

/**
 * The Installs tier: every org the app is in, then every org a default app has not
 * reached, each alphabetical by org. Not filtered by the query, so an app's install
 * count never depends on what was typed into a box.
 */
export function installsInOrder(entry: CatalogEntry): InstallsTierRow[] {
  return [
    ...[...entry.installs]
      .sort((a, b) => byText(a.org_slug, b.org_slug))
      .map(
        (install): InstallsTierRow => ({
          kind: "install",
          id: install.install_id,
          install,
          group: INSTALLED_GROUP
        })
      ),
    ...[...entry.not_installed]
      .sort((a, b) => byText(a.org_slug, b.org_slug))
      .map(
        (org): InstallsTierRow => ({
          kind: "pending",
          id: pendingId(org.org_id),
          org,
          group: NOT_INSTALLED_GROUP
        })
      )
  ];
}

/**
 * What a `?install=` id names inside an app, or `null` when it names nothing there.
 *
 * A pending id whose org has since been installed resolves to that install: the link was
 * right when it was made, and "no install with that id" would be the opposite of true.
 */
export function resolveInstall(entry: CatalogEntry, id: string): InstallsTierRow | null {
  const rows = installsInOrder(entry);
  const exact = rows.find((r) => r.id === id);
  if (exact) return exact;
  if (!id.startsWith(PENDING_PREFIX)) return null;
  const orgId = id.slice(PENDING_PREFIX.length);
  return rows.find((r) => r.kind === "install" && r.install.org_id === orgId) ?? null;
}

export interface CatalogSummary {
  apps: number;
  defaults: number;
  installs: number;
  failed: number;
  needsStore: number;
  /** Installs an operator has to act on: a failed migration or a missing store. */
  attention: number;
  notInstalled: number;
}

export function catalogSummary(entries: readonly CatalogEntry[]): CatalogSummary {
  const installs = entries.flatMap((e) => e.installs);
  const failed = installs.filter((i) => i.store === "failed").length;
  const needsStore = installs.filter((i) => i.store === "needs_store").length;
  return {
    apps: entries.length,
    defaults: entries.filter((e) => e.is_default).length,
    // The server's totals where it sent them: past 500 an entry's lists are cut, and
    // a count of what arrived would understate the catalog's reach.
    installs: entries.reduce((n, e) => n + (e.installs_total ?? e.installs.length), 0),
    failed,
    needsStore,
    attention: failed + needsStore,
    notInstalled: entries.reduce((n, e) => n + (e.not_installed_total ?? e.not_installed.length), 0)
  };
}

/** The URL for a selection. `null` clears a level; `q` is carried, never dropped. */
export function catalogHref(app: string | null, install: string | null, query: string): string {
  const params = new URLSearchParams();
  if (query) params.set("q", query);
  if (app) params.set("app", app);
  if (app && install) params.set("install", install);
  const qs = params.toString();
  return qs ? `${ROUTES.ADMIN.CATALOG}?${qs}` : ROUTES.ADMIN.CATALOG;
}

export interface CatalogPathSegment {
  label: string;
  to?: string;
}

/** The path bar: All apps › app › org, the last one not a link. */
export function catalogPath(
  entry: CatalogEntry | null,
  item: InstallsTierRow | null,
  query: string
): CatalogPathSegment[] {
  const segments: CatalogPathSegment[] = [{ label: "All apps" }];
  if (!entry) return segments;
  segments[0].to = catalogHref(null, null, query);
  segments.push({ label: entry.name });
  if (!item) return segments;
  segments[1].to = catalogHref(entry.app_id, null, query);
  segments.push({ label: item.kind === "install" ? item.install.org_slug : item.org.org_slug });
  return segments;
}
