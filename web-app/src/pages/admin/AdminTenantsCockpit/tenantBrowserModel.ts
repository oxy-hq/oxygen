import ROUTES from "@/libs/utils/routes";
import type { AdminOrgMeta, WorkspaceStatusId } from "@/services/api/adminTenants";
import { canReachAdminRoute, type Standing } from "../AdminLayout/adminNav";
import type { AdminProblem } from "../components/AdminToneTag";
import { formatCount } from "../utils";

/**
 * The tenants browser's derived state, kept pure so its rules are tested rather than
 * screenshotted. The shape is `/admin/apps`'s: a list of tenants, then the selected
 * org's pages, then — under Members and Workspaces — the member or workspace, then
 * whatever is selected.
 *
 * Everything here reads or writes the URL, because a tenant, a page or a workspace is
 * something an operator pastes into a thread.
 */

/** The three lists the admin rail opens this surface on. */
export type TenantType = "orgs" | "partners" | "users";

export const TENANT_TYPES: readonly { id: TenantType; label: string; noun: string }[] = [
  { id: "orgs", label: "Organizations", noun: "organizations" },
  { id: "partners", label: "Partners", noun: "partners" },
  { id: "users", label: "Users", noun: "users" }
];

/**
 * The pages of one organization, in the order the Pages tier lists them. The ids are
 * the old `?section=` values, so a link into the scrolling org page still lands.
 */
export const ORG_PAGES = [
  { id: "overview", label: "Overview" },
  { id: "members", label: "Members" },
  { id: "workspaces", label: "Workspaces" },
  { id: "activity", label: "Activity" },
  { id: "compiles", label: "Compiles" },
  { id: "oltp", label: "OLTP database" },
  { id: "settings", label: "Settings" }
] as const;

export type OrgPageId = (typeof ORG_PAGES)[number]["id"];

/** The pages whose content is a list of things, each of which gets its own tier. */
export type ItemPage = Extract<OrgPageId, "members" | "workspaces">;

export function isItemPage(page: OrgPageId): page is ItemPage {
  return page === "members" || page === "workspaces";
}

export function orgPageFrom(value: string | null): OrgPageId {
  return ORG_PAGES.find((p) => p.id === value)?.id ?? "overview";
}

/** An organization list filter; each one reads off a field the drained list carries. */
export type OrgFilter = "managed" | "direct" | "empty";

/**
 * A user list filter, narrowed on the server before paging: a role is sent as `?role=`, and
 * `no-org` as `?filter=no-org` (active people in no org). Home's "N active users in no org"
 * finding links to `?type=users&filter=no-org`, so that spelling is a contract.
 */
export type UserFilter = "staff" | "global_admin" | "app_operator" | "no-org";

export const ORG_FILTERS: readonly { id: OrgFilter; label: string; hint: string }[] = [
  { id: "managed", label: "Managed", hint: "Operated by a partner" },
  { id: "direct", label: "Direct", hint: "No partner: Oxy holds the relationship" },
  { id: "empty", label: "Empty", hint: "No members: provisioned but never used" }
];

export const USER_FILTERS: readonly { id: UserFilter; label: string; hint: string }[] = [
  { id: "staff", label: "Staff", hint: "Holds any platform grant" },
  { id: "global_admin", label: "Global Admin", hint: "Full console" },
  { id: "app_operator", label: "App Operator", hint: "Custom apps only" },
  { id: "no-org", label: "No org", hint: "Active, and a member of no organization" }
];

/** How many users one page of the Users list holds. */
export const USERS_PAGE_SIZE = 50;

/** The `GET /admin/users` query for the browser's state: one page, narrowed before paging. */
export function usersListQuery(
  { query, filter }: { query: string; filter: string | null },
  page: number
): {
  search?: string;
  role?: Exclude<UserFilter, "no-org">;
  filter?: "no-org";
  page: number;
  page_size: number;
} {
  const known = USER_FILTERS.find((f) => f.id === filter)?.id;
  const search = query.trim();
  return {
    search: search || undefined,
    role: known && known !== "no-org" ? known : undefined,
    filter: known === "no-org" ? "no-org" : undefined,
    // The server counts pages from 0; the pager from 1.
    page: Math.max(1, Math.floor(page) || 1) - 1,
    page_size: USERS_PAGE_SIZE
  };
}

/** Everything the URL says about the browser. */
export interface TenantSelection {
  type: TenantType;
  /** The selected org, partner or user. */
  id: string | null;
  /** The selected org's page. Only meaningful on `orgs` with an `id`. */
  page: OrgPageId;
  /** The member (user id) or workspace id under `page`, when it is an item page. */
  item: string | null;
  query: string;
  filter: string | null;
  /** Orgs managed by this partner only. */
  partner: string | null;
  view: "list" | "map";
  /**
   * A workspace named by an old `?type=workspaces&id=` link. It has to be resolved to
   * its org before the browser can draw it, so it is carried, not dropped.
   */
  legacyWorkspace: string | null;
}

/**
 * Read the URL. Old shapes are accepted on the way in so the links that already exist
 * keep landing: `?section=` (the scrolling org page's deep link) is the page, and a
 * `?type=workspaces` link is a workspace still to be placed under its org.
 */
export function readTenantSelection(params: URLSearchParams): TenantSelection {
  const rawType = params.get("type");
  const legacyWorkspace = rawType === "workspaces" ? params.get("id") : null;
  const type: TenantType =
    rawType === "partners" || rawType === "users" ? rawType : ("orgs" as const);
  const id = legacyWorkspace ? null : params.get("id");
  const page = orgPageFrom(params.get("page") ?? params.get("section"));
  const item = type === "orgs" && id && isItemPage(page) ? params.get("item") : null;
  return {
    type,
    id,
    page,
    item,
    query: params.get("q") ?? "",
    filter: params.get("filter"),
    partner: type === "orgs" ? params.get("partner") : null,
    view: params.get("view") === "map" ? "map" : "list",
    legacyWorkspace
  };
}

/** The parts of a selection a link names. Filters ride along so a link keeps its list. */
export type TenantLink = Pick<TenantSelection, "type"> &
  Partial<Pick<TenantSelection, "id" | "page" | "item" | "query" | "filter" | "partner">>;

/**
 * The URL for a selection. The default page is left out so an org's link is short, and
 * a page or item is never written without the org it belongs to.
 */
export function tenantHref(link: TenantLink): string {
  const params = new URLSearchParams({ type: link.type });
  if (link.query) params.set("q", link.query);
  if (link.filter) params.set("filter", link.filter);
  if (link.type === "orgs" && link.partner) params.set("partner", link.partner);
  if (link.id) {
    params.set("id", link.id);
    if (link.type === "orgs" && link.page && link.page !== "overview") {
      params.set("page", link.page);
      if (link.item && isItemPage(link.page)) params.set("item", link.item);
    }
  }
  return `${ROUTES.ADMIN.TENANTS}?${params.toString()}`;
}

/** Where a workspace lives in the browser: under its org's Workspaces page. */
export function workspaceHref(orgId: string, workspaceId: string, tab?: string | null): string {
  const href = tenantHref({ type: "orgs", id: orgId, page: "workspaces", item: workspaceId });
  return tab ? `${href}&tab=${encodeURIComponent(tab)}` : href;
}

/** Does the filter box's text match this org: its name or its slug. */
export function orgMatches(org: AdminOrgMeta, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return org.name.toLowerCase().includes(q) || org.slug.toLowerCase().includes(q);
}

function passesOrgFilter(org: AdminOrgMeta, filter: string | null): boolean {
  if (filter === "managed") return org.partner !== null;
  if (filter === "direct") return org.partner === null;
  if (filter === "empty") return org.member_count === 0;
  return true;
}

const byName = (a: { name: string }, b: { name: string }) =>
  a.name.localeCompare(b.name, undefined, { sensitivity: "base" });

/**
 * The Organizations tier: customer orgs only, alphabetical, narrowed by the filter box,
 * the chip and the partner.
 *
 * **Partners are left out**, because they are a population with a list of their own;
 * an org that is both appears there. **Alphabetical, not worst-first**: a column is for
 * finding a name, and type-ahead only works in the order a name implies.
 */
export function orgsInOrder(
  orgs: readonly AdminOrgMeta[],
  { query, filter, partner }: Pick<TenantSelection, "query" | "filter" | "partner">
): AdminOrgMeta[] {
  return orgs
    .filter((o) => !o.is_partner)
    .filter((o) => !partner || o.partner?.id === partner)
    .filter((o) => passesOrgFilter(o, filter))
    .filter((o) => orgMatches(o, query))
    .sort(byName);
}

/** Partner orgs the filter box matched, which the Organizations tier does not list. */
export function partnersMatching(orgs: readonly AdminOrgMeta[], query: string): AdminOrgMeta[] {
  if (!query.trim()) return [];
  return orgs.filter((o) => o.is_partner && orgMatches(o, query)).sort(byName);
}

export interface FilterChip {
  id: OrgFilter;
  label: string;
  hint: string;
  count: number;
}

/**
 * The org filter chips worth offering: only those that select a **proper subset** of
 * the customer orgs (`0 < n < total`). A chip that selects everything is not a filter
 * and one that selects nothing is a dead end — the fleet list's rule. A chip that is
 * already on stays, whatever it counts, so it can be turned off.
 */
export function orgFilterChips(orgs: readonly AdminOrgMeta[], active: string | null): FilterChip[] {
  const customers = orgs.filter((o) => !o.is_partner);
  return ORG_FILTERS.map((f) => ({
    ...f,
    count: customers.filter((o) => passesOrgFilter(o, f.id)).length
  })).filter((chip) => chip.id === active || (chip.count > 0 && chip.count < customers.length));
}

export interface OrgFleetSummary {
  total: number;
  managed: number;
  empty: number;
  partners: number;
}

export function orgFleetSummary(orgs: readonly AdminOrgMeta[]): OrgFleetSummary {
  const customers = orgs.filter((o) => !o.is_partner);
  return {
    total: customers.length,
    managed: customers.filter((o) => o.partner !== null).length,
    empty: customers.filter((o) => o.member_count === 0).length,
    partners: orgs.length - customers.length
  };
}

/**
 * The one toned word a workspace row may end with, or `null` when it is serving.
 * `not_oxy_project` is not a fault — the repository is simply not an Oxy project — so it
 * is quiet, not toned.
 */
export function workspaceProblem(status: WorkspaceStatusId): AdminProblem | null {
  if (status === "failed") return { label: "failed", tone: "danger" };
  if (status === "cloning") return { label: "cloning", tone: "warn" };
  return null;
}

/** The row that stands for the whole list in an item tier. */
export const ALL_ITEMS = "__all__";

export interface TenantPathSegment {
  label: string;
  to?: string;
}

/** What the path bar needs to name, beyond the URL. */
export interface TenantPathNames {
  entity?: string | null;
  item?: string | null;
}

/**
 * The path bar: `Organizations › Globex › Workspaces › Globex Analytics`, each segment a
 * link up to that tier and the last one, where you are, not a link.
 */
export function tenantPath(sel: TenantSelection, names: TenantPathNames): TenantPathSegment[] {
  const keep = { query: sel.query, filter: sel.filter, partner: sel.partner };
  const label = TENANT_TYPES.find((t) => t.id === sel.type)?.label ?? "Organizations";
  const trail: TenantPathSegment[] = [{ label, to: tenantHref({ type: sel.type, ...keep }) }];
  if (sel.id) {
    trail.push({
      label: names.entity ?? sel.id,
      to: tenantHref({ type: sel.type, id: sel.id, ...keep })
    });
    if (sel.type === "orgs" && sel.page !== "overview") {
      const page = ORG_PAGES.find((p) => p.id === sel.page);
      trail.push({
        label: page?.label ?? sel.page,
        to: tenantHref({ type: "orgs", id: sel.id, page: sel.page, ...keep })
      });
      if (sel.item) trail.push({ label: names.item ?? sel.item });
    }
  }
  return trail.map((segment, i) => (i === trail.length - 1 ? { label: segment.label } : segment));
}

/**
 * Where an old org link lands: `/admin/orgs/:id?section=compiles` (the scrolling page's
 * anchor) or `?tab=compiles` (the tabbed page before it) is that org's Compiles page.
 */
export function legacyOrgHref(orgId: string, search: string): string {
  const params = new URLSearchParams(search);
  const page = orgPageFrom(params.get("page") ?? params.get("section") ?? params.get("tab"));
  return tenantHref({ type: "orgs", id: orgId, page });
}

/** Where an old user link lands: the Users list with that user open. */
export function legacyUserHref(userId: string): string {
  return tenantHref({ type: "users", id: userId });
}

/**
 * Whether this principal may be on the tenants browser at all — any of the Organizations,
 * Partners or Users rail entries, the layout guard's own rule.
 *
 * The old org, user and workspace pages were reachable by any staff member: their routes
 * were in no rail entry, and the server only checks scope. An App Operator (custom apps
 * only) follows a workspace link from an app's access pane; sending them into a browser
 * the guard bounces them off would take away a page they could open before. So the old
 * routes redirect only someone who can land, and draw the page itself for everyone else.
 */
export function reachesTenantsBrowser(standing: Standing): boolean {
  return canReachAdminRoute(ROUTES.ADMIN.TENANTS, standing);
}

/** Where an org page's links go when the browser is out of reach: the old routes. */
export function standaloneOrgPageHref(orgId: string, page: OrgPageId): string {
  const base = ROUTES.ADMIN.ORG_DETAIL(orgId);
  return page === "overview" ? base : `${base}?section=${page}`;
}

/**
 * "1–50 of 1,240": where this page sits in the directory. A server that sends no total says
 * only what is shown, and "more" when a next page exists.
 */
export function usersPageLabel(
  page: number,
  shown: number,
  total: number | null,
  hasMore: boolean
) {
  if (shown === 0) return "none";
  const first = (page - 1) * USERS_PAGE_SIZE + 1;
  const range = `${formatCount(first)}–${formatCount(first + shown - 1)}`;
  if (total !== null) return `${range} of ${formatCount(total)}`;
  return hasMore ? `${range} · more` : `${range}`;
}
