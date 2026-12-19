/**
 * The admin console's route map, and every question asked of it.
 *
 * Pure on purpose — no JSX, no hooks, no `services/env`. It lived inside the sidebar
 * component, which meant the route guard's unit test had to boot jsdom to reach a function
 * that touches neither the DOM nor the network, and that the layout imported a component
 * file to get a predicate.
 */
import {
  AppWindowIcon,
  BinocularsIcon,
  BuildingsIcon,
  ChartLineIcon,
  CubeIcon,
  DatabaseIcon,
  FileTextIcon,
  FlagIcon,
  FlowArrowIcon,
  GaugeIcon,
  GraphIcon,
  HandshakeIcon,
  HeartbeatIcon,
  KeyIcon,
  PulseIcon,
  ScrollIcon,
  ShieldCheckIcon,
  SquaresFourIcon,
  UsersIcon,
  WarehouseIcon
} from "@phosphor-icons/react";
import type { ComponentType } from "react";
import ROUTES from "@/libs/utils/routes";
import type { PlatformCapability } from "@/types/auth";

/**
 * The rail's groups, in the order they are rendered. Their labels are here rather than
 * in the sidebar because the topbar breadcrumb names them too.
 *
 * Four groups, by the question an operator brings: is something broken (Health), who is
 * on the platform and what do they run (Tenants), what does it cost (Cost & usage), and
 * who may do what (Access). They replaced a fifteen-item "Operations" group that held
 * all four questions in the order the pages happened to be built.
 */
export const ADMIN_NAV_GROUPS = {
  health: "Health",
  tenants: "Tenants",
  cost: "Cost & usage",
  access: "Access"
} as const;

export type AdminNavGroup = keyof typeof ADMIN_NAV_GROUPS;

export type AdminNavItem = {
  to: string;
  label: string;
  icon: ComponentType<{ className?: string }>;
  /** When true, render only for Global Owners (the OXY_OWNER env-var allow-list). */
  ownerOnly?: boolean;
  /**
   * The platform capability this page needs — the same one its router gate names in
   * `crates/app/src/server/api/admin/mod.rs`. Keeping the two in step is what stops the
   * nav from offering a room the server will 403; when they drift, the server wins and
   * the user gets a dead link.
   */
  capability?: PlatformCapability;
  /** Which rail group the item sits under. Labels live in [`ADMIN_NAV_GROUPS`]. */
  group: AdminNavGroup;
};

/**
 * Every admin route and the standing it needs. **The one map** — `AdminLayout`'s
 * route guard reads it too, via [`canReachAdminRoute`].
 *
 * It was not the one map: the layout carried its own hardcoded list of path prefixes a
 * non-owner could reach, written before capabilities existed. Adding a capability to a
 * nav item made it appear and then bounce, because the two lists disagreed — which is
 * how `Staff access` shipped visible and unreachable for every Global Admin.
 *
 * Order is the rail's order within each group, and the first reachable entry is where
 * [`firstReachableAdminRoute`] sends someone, so the groups are kept contiguous.
 */
export const ADMIN_NAV: AdminNavItem[] = [
  // ── Health ────────────────────────────────────────────────────────────────
  {
    to: ROUTES.ADMIN.WORKSPACE_HEALTH,
    label: "Workspace health",
    icon: HeartbeatIcon,
    capability: "operate_platform",
    group: "health"
  },
  {
    to: ROUTES.ADMIN.INTERNAL_JOBS,
    label: "Internal jobs",
    icon: PulseIcon,
    capability: "operate_platform",
    group: "health"
  },
  // The isolated runs and what each sandbox reported. The server mounts it under
  // `Action::PlatformOperate` (`oxy-api-admin`'s `/isolation` nest), as Internal jobs.
  {
    to: ROUTES.ADMIN.ISOLATION,
    label: "Sandboxes",
    icon: CubeIcon,
    capability: "operate_platform",
    group: "health"
  },
  {
    to: ROUTES.ADMIN.COMPILES,
    label: "Compile revisions",
    icon: FileTextIcon,
    capability: "operate_platform",
    group: "health"
  },
  // Deployment-wide operational config, beside Workspace health / routing /
  // metrics — the server gates it on exactly that capability
  // (`admin::router()` mounts `airway_config` under
  // `cap(Action::PlatformOperate)`), so this must too.
  //
  // It was `ownerOnly: true`, written when the surface really was mounted
  // under the strict OXY_OWNER guard. When the backend moved to the
  // capability, this entry did not, and the two disagreeing is worse than
  // either alone: `canReachAdminRoute` votes with the same rule, so a
  // `operate_platform` holder was bounced off a page the API would serve them
  // — the link absent, the route redirecting, and `GET /admin/airway/config`
  // returning 200 the whole time.
  //
  // The original rationale (a policy flip can halt every pipeline of a kind)
  // is real and is answered where it belongs: the page previews the blast
  // radius and confirms a save that is not provably clean. It is not an
  // argument for a *narrower audience* than the endpoint has.
  {
    to: ROUTES.ADMIN.AIRWAY,
    label: "Airway",
    icon: GraphIcon,
    capability: "operate_platform",
    group: "health"
  },
  // What Airhouse reports about itself. Same capability as the warehouses list
  // under Tenants: the server mounts both under `Action::PlatformAirhouse`.
  {
    to: ROUTES.ADMIN.AIRHOUSE_STATS,
    label: "Airhouse stats",
    icon: ChartLineIcon,
    capability: "operate_platform",
    group: "health"
  },

  // ── Tenants ───────────────────────────────────────────────────────────────
  // Tenant management: the unified, relationship-first directory of orgs /
  // partners / users (workspaces live one level down, inside their org). Each
  // entry is a shortcut to one entity type of the SAME surface — clicking
  // "Partners" here is identical to picking Partners in the directory's own
  // header switcher (both just drive `?type=`). Open to owner OR app admin.
  {
    to: ROUTES.ADMIN.TENANTS_OF("orgs"),
    label: "Organizations",
    icon: BuildingsIcon,
    capability: "manage_org_settings",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.TENANTS_OF("partners"),
    label: "Partners",
    icon: HandshakeIcon,
    capability: "manage_partners",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.TENANTS_OF("users"),
    label: "Users",
    icon: UsersIcon,
    capability: "manage_members",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.CUSTOMER_APPS,
    label: "Custom apps",
    icon: AppWindowIcon,
    capability: "manage_apps",
    group: "tenants"
  },
  // Built-in apps: what Oxy installs into every org, and each install's store.
  {
    to: ROUTES.ADMIN.CATALOG,
    label: "Catalog",
    icon: SquaresFourIcon,
    capability: "manage_apps",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.OLTP,
    label: "OLTP databases",
    icon: DatabaseIcon,
    // Provisioning creates a billable project, so this matches the route gate
    // (`Action::PlatformOltp` → `operate_platform`) rather than `manage_apps`.
    capability: "operate_platform",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.AIRHOUSE,
    label: "Airhouse warehouses",
    icon: WarehouseIcon,
    // Same gate as OLTP: both provision a tenant's data plane, and a grant that
    // could create one but not the other would need a story for why.
    capability: "operate_platform",
    group: "tenants"
  },
  // One org's declared data flow, across its pipelines, stores and apps. Gated
  // like Airway: the endpoint adds `cap(Action::PlatformOperate)` on top of the
  // custom-apps stack, since it reads pipelines as well as apps.
  {
    to: ROUTES.ADMIN.DATA_FLOW,
    label: "Data flow",
    icon: FlowArrowIcon,
    capability: "operate_platform",
    group: "tenants"
  },
  {
    to: ROUTES.ADMIN.EXPLORER,
    label: "Explorer",
    icon: BinocularsIcon,
    capability: "view_tenants",
    group: "tenants"
  },

  // ── Cost & usage ──────────────────────────────────────────────────────────
  // What an org costs us and how its apps perform — and, at
  // `/admin/observability/weekly`, the Monday usage report that used to be a page
  // of its own. Gated like the other fleet-wide readouts — the server mounts the
  // whole section, and every `/admin/usage-report` API route, under
  // `PlatformOperate` — and deliberately NOT `manage_apps`: an App Operator ships
  // custom apps and nothing else, and what every tenant costs the company is not
  // part of shipping one.
  {
    to: ROUTES.ADMIN.OBSERVABILITY,
    label: "Observability",
    icon: GaugeIcon,
    capability: "operate_platform",
    group: "cost"
  },

  // ── Access ────────────────────────────────────────────────────────────────
  // "Global admins" manages the `app_admins` table itself — "promotion /
  // demotion of admin", strict Global Owner only.
  {
    to: ROUTES.ADMIN.APP_ADMINS,
    // Matches the page's own <h1>. "Global admins" predates App Operator and named
    // one of the two roles the page administers, so the nav read as a different
    // surface from the one it opened.
    label: "Staff access",
    icon: ShieldCheckIcon,
    capability: "manage_platform_grants",
    group: "access"
  },
  // One list of every credential staff can mint or revoke. The entry takes the widest
  // of its three kinds' gates — app publish tokens, which the server mounts under
  // `cap(Action::PlatformApps)` — and each kind on the page is gated by its own rule
  // (`TOKEN_KINDS` in `AdminTokens/tokenRows.ts`), so a narrower grant sees fewer kinds,
  // not a 403. It replaced three pages, one of which (publish tokens) had no rail entry
  // at all and was reachable only from a count in the app console.
  {
    to: ROUTES.ADMIN.TOKENS,
    label: "Tokens",
    icon: KeyIcon,
    capability: "manage_apps",
    group: "access"
  },
  {
    to: ROUTES.ADMIN.FEATURE_FLAGS,
    label: "Feature flags",
    icon: FlagIcon,
    capability: "operate_platform",
    group: "access"
  },
  {
    to: ROUTES.ADMIN.AUDIT,
    label: "Audit log",
    icon: ScrollIcon,
    capability: "view_audit",
    group: "access"
  }
];

/** The standing a nav rule is evaluated against. */
export type Standing = { isOwner: boolean; capabilities: PlatformCapability[] };

/** The part of an entry that says who may reach it — all [`itemReachable`] reads. */
export type AdminNavRule = Pick<AdminNavItem, "ownerOnly" | "capability">;

/** The rule for ONE entry. Owner-only rooms are a boolean the capability model
 * deliberately cannot reach; everything else names a capability; an entry with neither is
 * open to any staff member who got through the console door. */
export function itemReachable(item: AdminNavRule, { isOwner, capabilities }: Standing): boolean {
  if (item.ownerOnly) return isOwner;
  // Root satisfies every capability, the same short-circuit `may_delegate` and
  // `platform_grants` apply server-side. Reading only `capabilities` happened to work
  // because `/user` sends the owner `Cap::ALL` — a server implementation detail this
  // file should not be leaning on, and one that would blank the owner's own console the
  // day that read fails and returns an empty list.
  if (item.capability) return isOwner || capabilities.includes(item.capability);
  return true;
}

/**
 * What the personal Settings page needs. It is not a rail entry — it holds one person's
 * preferences, not a surface of the platform — so its rule cannot be looked up by route
 * the way [`navItemReachable`] does, and is stated here instead, beside the others.
 *
 * `operate_platform` because the page opens on the caller's own usage-report email, and
 * the server gates that endpoint on exactly this capability. It is the door to the page;
 * a section behind a narrower gate states its own rule below and is hidden without it.
 */
const ADMIN_SETTINGS_RULE: AdminNavRule = { capability: "operate_platform" };

/** May this principal use the Settings page — and so be offered the link to it? */
export function adminSettingsReachable(standing: Standing): boolean {
  return itemReachable(ADMIN_SETTINGS_RULE, standing);
}

/**
 * What it takes to decide who *else* is emailed the usage report — the list on the
 * Settings page, and the switch on another person's row.
 *
 * `manage_platform_grants`, not the page's own `operate_platform`: switching your own
 * email off is a preference, switching someone else's off is a decision about them, and
 * the server gates the two `recipients` routes accordingly. The section is hidden and its
 * list is not fetched without it, so a narrower grant sees a shorter page, not a 403.
 */
const USAGE_REPORT_RECIPIENTS_RULE: AdminNavRule = { capability: "manage_platform_grants" };

/** May this principal see, and change, who gets the usage report? */
export function usageReportRecipientsReachable(standing: Standing): boolean {
  return itemReachable(USAGE_REPORT_RECIPIENTS_RULE, standing);
}

/** An entry's path, without the query it carries for the directory's `?type=` tabs. */
const navPath = (to: string) => to.split("?")[0];

/**
 * May this principal see the rail entry at `to` — and so fetch what that entry says about
 * itself (a count, a badge, a home-page section)? `itemReachable`, looked up by route, for
 * code that holds a path rather than an item. An unknown path is `false`: a fetch whose
 * result nobody may see is a 403 waiting to toast.
 *
 * The rail's workspace-health badge fetched unconditionally, so an App Operator — who
 * holds no `operate_platform` and is never shown Workspace health — got "You don't have
 * permission to do this." on every admin page.
 */
export function navItemReachable(to: string, standing: Standing): boolean {
  const item = ADMIN_NAV.find((i) => navPath(i.to) === navPath(to));
  return item ? itemReachable(item, standing) : false;
}

/**
 * May this principal reach `pathname`? The route-guard half of the same map the sidebar
 * filters on, so a visible item is always a reachable one.
 *
 * **Not the per-item rule.** Three entries — Organizations, Partners, Users — are all
 * `/admin/tenants` with three *different* capabilities, so "longest match wins, then
 * apply its rule" would bounce someone holding `manage_members` but not
 * `manage_org_settings` off a page they can plainly use. The route is reachable if **any**
 * entry pointing at it is. The sidebar still decides per item, which is why the two
 * cannot share one rule verbatim: one asks "may I see this link", the other "may I be on
 * this page".
 *
 * The query string has to come off before matching. With it left on, `i.to` was
 * `/admin/tenants?type=orgs` and `location.pathname` is `/admin/tenants`, so no tenant
 * entry could ever match, `match` was undefined, and the guard returned `true`
 * unconditionally for the largest group in the map — a rule stated in a comment that the
 * code did not apply, which is the defect this function was written to end.
 *
 * Unknown paths return `true`: this is a redirect for a stale bookmark, not an
 * authorization control — the server decides, and guessing "deny" would bounce a route
 * that simply is not in the nav (a detail page, say).
 */
export function canReachAdminRoute(pathname: string, standing: Standing): boolean {
  const candidates = ADMIN_NAV.filter((i) => {
    const p = navPath(i.to);
    // Segment boundary, so `/admin/apps/<id>` inherits `/admin/apps` but a future
    // `/admin/apps-registry` does not.
    return pathname === p || pathname.startsWith(`${p}/`);
  });
  if (candidates.length === 0) return true;

  // Most specific path wins; every entry AT that path gets a vote.
  const longest = Math.max(...candidates.map((i) => navPath(i.to).length));
  return candidates
    .filter((i) => navPath(i.to).length === longest)
    .some((i) => itemReachable(i, standing));
}

/**
 * The first admin route this principal can actually use — where to send someone who
 * landed somewhere they cannot be.
 *
 * `AdminLayout` bounced to Custom apps, which is itself gated on `manage_apps`. Every
 * role shipping today holds it (Global Admin via `Cap::ALL`, App Operator
 * by definition), so the bounce lands. But the point of this branch is that a narrower
 * preset is now cheap to add, and the first one that omits `manage_apps` — an audit-only
 * or grants-only role — would `Navigate` to a page the guard immediately bounces it off
 * again. A redirect cycle, not a bounce.
 *
 * The sidebar already needed this for its logo link, "so each role lands somewhere it can
 * actually use". Same map, same rule, one definition.
 */
export function firstReachableAdminRoute(standing: Standing): string {
  // `/` rather than a hardcoded admin route: a principal with nothing visible has no
  // admin landing place, and the layout guard above sends them home anyway.
  return ADMIN_NAV.find((i) => itemReachable(i, standing))?.to ?? "/";
}

/**
 * Pages that have a title but no rail entry: the cross-org workspace directory the
 * tenants surface links down into; the weekly usage report, a view of Observability;
 * and Settings, which is reached from the rail footer's user menu.
 */
const UNLISTED_TITLES: Record<string, string> = {
  // The console home. Deliberately not a rail entry — the rail's logo is its affordance.
  [ROUTES.ADMIN.ROOT]: "Operations",
  // Prefixes of the org and user detail pages. Their list pages are gone — each
  // redirects to its tenants rail — but `/admin/orgs/<id>` still needs a name and a group.
  "/admin/orgs": "Organizations",
  "/admin/users": "Users",
  [ROUTES.ADMIN.WORKSPACES]: "Workspaces",
  // Named exactly: it sits under Observability's path, so a prefix scan would call it
  // "Observability" — right group, wrong page.
  [ROUTES.ADMIN.OBSERVABILITY_WEEKLY]: "Weekly app usage",
  [ROUTES.ADMIN.SETTINGS]: "Settings"
};

/**
 * Unlisted pages that are not tenant pages. Every other unlisted page is a directory the
 * tenants surface links down into, which is why "unlisted" defaults to that group — and
 * why a page that is unlisted for a different reason has to be named here, or its
 * breadcrumb reads `Admin / Tenants / Settings`.
 */
const UNLISTED_OUTSIDE_TENANTS = new Set<string>([
  // One person's preferences. It belongs to no group at all.
  ROUTES.ADMIN.SETTINGS
]);

/**
 * What to call the page at `pathname` — read off the same map the rail renders, so a
 * page's name in the rail and its name in the topbar cannot disagree.
 *
 * They did: the layout kept its own `PAGE_TITLES` table, a third copy after the rail label
 * and the page's `<h1>`, and the three drifted ("Compile revisions" / "Compiles",
 * "Tenants overview" / "Operator overview" / "Organizations").
 *
 * `search` matters for exactly one path. Organizations, Partners and Users are three rail
 * entries on `/admin/tenants`, told apart only by `?type=`.
 */
export function adminPageTitle(pathname: string, search = ""): string {
  const within = (p: string) => pathname === p || pathname.startsWith(`${p}/`);
  const type = new URLSearchParams(search).get("type") ?? "orgs";

  // An exactly-registered page wins outright, because two of them sit *under* another
  // entry's path: the home is a prefix of every admin route, and the tenants overview
  // lives beneath `/admin/tenants`. A prefix scan names both after their parent.
  const exact = UNLISTED_TITLES[pathname];
  if (exact) return exact;

  const listed = ADMIN_NAV.filter((i) => within(navPath(i.to)))
    // Most specific path first, so `/admin/apps/<id>` reads "Custom apps".
    .sort((a, b) => navPath(b.to).length - navPath(a.to).length);
  const byType = listed.find(
    (i) => new URLSearchParams(i.to.split("?")[1] ?? "").get("type") === type
  );
  const hit = byType ?? listed[0];
  if (hit) return hit.label;

  const unlisted = Object.keys(UNLISTED_TITLES)
    .filter((p) => p !== ROUTES.ADMIN.ROOT && within(p))
    .sort((a, b) => b.length - a.length)[0];
  return unlisted ? UNLISTED_TITLES[unlisted] : "Admin";
}

/**
 * Which group the page at `pathname` belongs to, or `null` for a page outside the rail.
 * The topbar reads this so the breadcrumb states the whole position — `Admin / Tenants /
 * Organizations` — instead of the page repeating its own group as an eyebrow, which is
 * where the third copy of every page title used to live.
 */
export function adminPageGroup(pathname: string, search = ""): AdminNavGroup | null {
  const within = (p: string) => pathname === p || pathname.startsWith(`${p}/`);
  const type = new URLSearchParams(search).get("type") ?? "orgs";
  const listed = ADMIN_NAV.filter((i) => within(navPath(i.to))).sort(
    (a, b) => navPath(b.to).length - navPath(a.to).length
  );
  const byType = listed.find(
    (i) => new URLSearchParams(i.to.split("?")[1] ?? "").get("type") === type
  );
  const hit = byType ?? listed[0];
  if (hit) return hit.group;
  // The flat directories the tenants surface links down into have no rail entry of their
  // own, but they are plainly tenant pages.
  const unlisted = Object.keys(UNLISTED_TITLES)
    .filter((p) => p !== ROUTES.ADMIN.ROOT && within(p))
    .sort((a, b) => b.length - a.length)[0];
  // Settings belongs to no group; the home is not a tenant page either, and being every
  // path's prefix it would claim all of them.
  return unlisted && !UNLISTED_OUTSIDE_TENANTS.has(unlisted) ? "tenants" : null;
}
