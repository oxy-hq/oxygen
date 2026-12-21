import {
  DatabaseIcon,
  EyeIcon,
  GearIcon,
  KeyIcon,
  LockKeyIcon,
  MapPinIcon,
  type Icon as PhosphorIcon,
  PulseIcon,
  ShareNetworkIcon,
  SlidersHorizontalIcon,
  UsersIcon
} from "@phosphor-icons/react";
import type { SettingsSection } from "@/components/settings/settingsRoute";
import { API_TOKENS_TABS, SECRETS_TABS } from "./tabs";

type NavIcon = PhosphorIcon | React.ComponentType<{ className?: string }>;

/**
 * Which authority a nav item needs. The two are independent, and conflating
 * them is what this gate exists to prevent: the backend resolves workspace
 * access as `max(org_derived_role, workspace_member_override)`
 * (`workspace_context.rs::resolve_effective_role`), so an org **Member** can
 * hold workspace **Admin** through an explicit `workspace_members` row.
 *
 * Gating an org-scoped item on workspace role would therefore hide it from
 * someone the server authorizes, and the reverse would show it to someone the
 * server will 403. Name the axis per item and the nav matches what the API will
 * actually allow.
 *
 * `staff` is a third, unrelated axis: Oxy platform staff (`is_owner ||
 * is_app_admin`), for tools that are never the customer's whatever their role
 * in the tenant — an org owner does not clear it.
 */
export type NavGate = "orgAdmin" | "workspaceAdmin" | "staff";

/** The conditions a page, or one part of a page, is shown under. Every one is optional. */
export interface NavGates {
  /** Omit to show it to every member of the org/workspace. */
  requires?: NavGate;
  /**
   * It writes the workspace's config (databases, linked repositories,
   * secrets, connections), which is the Oxygen Nexus's: its routes refuse a
   * caller Nexus is not open to. Independent of `requires` — a workspace
   * admin who may not use Nexus is not shown it. See `canUseFactory`.
   */
  requiresFactory?: boolean;
  /**
   * It reads or writes the org itself, so it is hidden when no org is loaded —
   * staff and app operators outside any org, or someone holding only pending invites.
   */
  needsOrg?: boolean;
  /**
   * It reads data the server keys by the org's workspace (its routes take a
   * workspace id), so it is hidden while the org has none — an org still being set up.
   * Each org has exactly one workspace and no screen names it, which is why no nav group
   * is called "Workspace" any more.
   */
  needsWorkspace?: boolean;
}

/**
 * One part of a page that holds several: a tab, or a block in a stack.
 *
 * **Why parts exist.** Settings had 21 pages, and most of the clutter was pages that did one
 * job between them — Members, Role overrides, Teams, App access and Roles all answered "who
 * can do what". Merging them into one page could not merge their gates, which differ (a
 * member reads the roster, only an admin edits Teams), so each part keeps its own and the
 * page shows the parts the viewer clears. The page is in the nav when any part is.
 */
export interface NavPart extends NavGates {
  /** A tab id, or the anchor of a block. Part of a URL people hold: never rename one. */
  id: string;
  /** The tab's label, or the block's heading. Omit for a block that draws its own. */
  label?: string;
}

interface NavItem extends NavGates {
  value: SettingsSection;
  label: string;
  icon: NavIcon;
  /**
   * One sentence: what this page is for. The shell renders it under the title for every
   * section, so a section never has to draw its own header and none can be missing one —
   * General and Integration each shipped with no heading at all.
   *
   * House style: sentence case, 20 words or fewer, no file names and no code identifiers.
   */
  description?: string;
  /**
   * Extra words the nav filter matches, for what the label does not say. "Quiet hours" lives
   * inside Preferences and "rotate" inside API tokens, and neither word is on screen until
   * you have already found the page. The labels of pages merged into this one go here too,
   * so typing an old name still finds where it went.
   */
  keywords?: readonly string[];
  /**
   * The page's parts, each with its own gates. `tabs` draws one at a time behind a tab bar;
   * `stack` draws them all, one under the other, and a link naming one scrolls to it.
   */
  parts?: readonly NavPart[];
  layout?: "tabs" | "stack";
  /**
   * Every tab id a link may name, for a page whose section decides its own tabs (API tokens,
   * Secrets) or names more than its parts (People's `roles`, a view of App access). Defaults
   * to the parts' ids.
   */
  tabs?: readonly string[];
}

export interface NavGroup {
  label: string;
  items: NavItem[];
}

export interface VisibleNavGroup extends NavGroup {
  subtitle?: string;
}

/**
 * The settings nav: nine pages in three groups, by what the user came to do.
 *
 * **It was 21 pages in 7 groups**, and before that two groups split by which server axis
 * authorises the route. Neither told a reader where a thing lived. Pages that answered the
 * same question were merged into one page of tabs or blocks (`parts`), and each part kept
 * the gate it had, so nothing became visible to anyone who could not see it before.
 *
 * **No address broke.** Every id that stopped being a page is in `RENAMED_SECTIONS`, which
 * sends it to the page and tab it now lives on — emails already sent and published `oxyc`
 * versions name these ids.
 *
 * Ungated items are the ones a plain Member can actually use: the org and workspace rosters
 * are readable by any member server-side, and My activity is filtered to the caller's own
 * history (`thread.rs::get_logs` filters on `user_id`). Everything else needs an admin ring,
 * so it stays out of the nav rather than rendering a panel the API will refuse to fill.
 */
export const CLOUD_NAV: NavGroup[] = [
  // First on purpose: it needs no org, no workspace and no role, so every viewer — including
  // a Member, and someone who holds nothing but a pending invite — lands on a page that is
  // theirs and works.
  {
    label: "You",
    items: [
      {
        // The id is Notifications', not Appearance's: notification emails link to it.
        // Appearance was one control and is now the first block on this page.
        value: "account.notifications",
        label: "Preferences",
        icon: SlidersHorizontalIcon,
        description: "Your theme, and how Oxygen tells you about things.",
        keywords: [
          "notifications",
          "appearance",
          "theme",
          "dark mode",
          "light mode",
          "quiet hours",
          "email",
          "push",
          "slack",
          "mute",
          "pause",
          "devices",
          "digest"
        ],
        layout: "stack",
        parts: [
          { id: "appearance", label: "Theme" },
          { id: "notifications", label: "Notifications" }
        ]
      },
      {
        value: "workspace.activity_logs",
        label: "My activity",
        icon: PulseIcon,
        description: "Everything you have run here, newest first.",
        keywords: ["history", "audit", "logs", "queries", "runs"],
        needsWorkspace: true
      }
    ]
  },
  {
    label: "Organization",
    items: [
      {
        // Oxy staff access is on this page: it and partner publishing both answer "who from
        // outside may act in our org", and one of them was already here.
        value: "organization.general",
        label: "General",
        icon: GearIcon,
        description: "Your organization's name, logo, address and who from outside may enter it.",
        keywords: [
          "name",
          "logo",
          "slug",
          "url",
          "rename",
          "delete",
          "danger zone",
          "oxy staff access",
          "support",
          "assume",
          "impersonate",
          "kill switch",
          "partner"
        ],
        requires: "orgAdmin",
        needsOrg: true
      },
      {
        // The id is the roster's, which every member may read, so the page stays in a
        // member's nav with that one tab. The other tabs need an admin, as their pages did.
        value: "organization.members",
        label: "People",
        icon: UsersIcon,
        description: "Who is in your organization, their teams, and what each one can open.",
        keywords: [
          "members",
          "invite",
          "role",
          "owner",
          "admin",
          "remove",
          "users",
          "seats",
          "teams",
          "group",
          "app access",
          "grant",
          "permission",
          "roles",
          "who can",
          "role overrides",
          "data access",
          "override"
        ],
        needsOrg: true,
        layout: "tabs",
        parts: [
          { id: "members", label: "Members" },
          { id: "teams", label: "Teams", requires: "orgAdmin" },
          { id: "app_access", label: "App access", requires: "orgAdmin" },
          // Was Role overrides: an org role raised or lowered for data access only. Readable
          // by any member, like the roster.
          { id: "data_access", label: "Data access", needsWorkspace: true }
        ],
        // `roles` is App access drawn by person (the Roles page), so its link lands there.
        tabs: ["members", "teams", "app_access", "roles", "data_access"]
      },
      {
        // Crew are a different population from members: a PIN and a kiosk, no email and no
        // organization membership. Locations and Positions are the graph they work in, and
        // a location's positions are filled from Locations — three pages for one setup.
        value: "organization.locations",
        label: "Locations & crew",
        icon: MapPinIcon,
        description:
          "Your places, the jobs people hold there, and the crew who sign in with a PIN.",
        keywords: [
          "locations",
          "site",
          "store",
          "branch",
          "venue",
          "timezone",
          "address",
          "reach",
          "positions",
          "job",
          "title",
          "crew",
          "worker",
          "pin",
          "kiosk",
          "tablet",
          "enroll",
          "shift"
        ],
        requires: "orgAdmin",
        needsOrg: true,
        layout: "tabs",
        parts: [
          { id: "locations", label: "Locations" },
          { id: "positions", label: "Positions" },
          { id: "crew", label: "Crew" }
        ]
      }
    ]
  },
  {
    label: "Data & integrations",
    items: [
      {
        // Ungated for a member: the Airhouse credential minted is per-user, TTL-bounded and
        // role-scoped (`airhouse_role_for` maps Member to `UserRole::Reader`, broker.rs), and
        // the app database block returns schema metadata, no credentials. Only outside
        // warehouses, which write the workspace config, need an admin and Nexus.
        value: "workspace.airhouse",
        label: "Data",
        icon: DatabaseIcon,
        description: "Your warehouse, your apps' database, and the outside warehouses you read.",
        keywords: [
          "airhouse",
          "warehouse",
          "connection string",
          "credentials",
          "catalog",
          "duckdb",
          "sql",
          "app database",
          "oltp",
          "postgres",
          "schema",
          "snowflake",
          "bigquery",
          "clickhouse"
        ],
        needsWorkspace: true,
        layout: "stack",
        parts: [
          { id: "warehouse", label: "Warehouse" },
          { id: "app_database", label: "App database" },
          {
            id: "external",
            label: "Outside warehouses",
            requires: "workspaceAdmin",
            requiresFactory: true
          }
        ]
      },
      {
        // Every outside service linked to Oxygen, on one page. These were three pages under
        // three labels that all meant "an outside service is linked": GitHub and Slack, API
        // credentials, and Data sources.
        value: "organization.integration",
        label: "Integrations",
        icon: ShareNetworkIcon,
        description: "GitHub, Slack, and the outside services your apps read from.",
        keywords: [
          "github",
          "slack",
          "repository",
          "repo",
          "git",
          "channel",
          "connect",
          "data sources",
          "toast",
          "unifi",
          "weather",
          "besttime",
          "api credentials",
          "oauth",
          "google drive",
          "quickbooks",
          "provider"
        ],
        layout: "stack",
        parts: [
          // Draws its own GitHub and Slack headings.
          { id: "github_slack", requires: "orgAdmin", needsOrg: true },
          {
            id: "data_sources",
            label: "Data sources",
            requires: "workspaceAdmin",
            needsWorkspace: true
          },
          {
            id: "connected_apis",
            label: "Connected APIs",
            requires: "workspaceAdmin",
            requiresFactory: true,
            needsWorkspace: true
          }
        ]
      },
      {
        // Values Oxygen keeps for the org's apps, agents and databases. They are
        // stored under the org's one workspace and its routes check the workspace
        // role and the Nexus grant, so the item carries those gates rather than
        // `orgAdmin` — name the axis the server enforces (see `NavGate`).
        value: "organization.secrets",
        label: "Secrets",
        icon: LockKeyIcon,
        description: "Values your apps and agents read at run time, stored encrypted.",
        keywords: ["env", "environment variable", "api key", "credential", "password", "token"],
        requires: "workspaceAdmin",
        requiresFactory: true,
        needsWorkspace: true,
        tabs: SECRETS_TABS
      },
      {
        // Every token that lets something call Oxygen, in one place: the viewer's own
        // personal access tokens, and for org admins the service accounts, every token
        // reaching the org, and the token policy. Ungated because a personal token is
        // always its owner's to manage; the admin tabs are gated inside the section.
        //
        // No `needsOrg`: a personal access token spans orgs and needs none, so a signed-in
        // person with no current org still reaches their own.
        value: "organization.api_tokens",
        label: "API tokens",
        icon: KeyIcon,
        description: "Tokens that let a script, a CI job or an agent call Oxygen as you.",
        keywords: [
          "pat",
          "personal access token",
          "service account",
          "rotate",
          "revoke",
          "expire",
          "oidc",
          "ci",
          "github actions",
          "api key",
          "policy"
        ],
        tabs: API_TOKENS_TABS
      }
    ]
  },
  {
    // Oxy staff only — previews are a staff tool, never the customer's, so a
    // tenant admin does not see this either. See `useCanUsePreviews`. Its own group
    // rather than hidden among the customer's pages, so staff can see at a glance
    // which rows are theirs and not the tenant's.
    label: "Oxy staff",
    items: [
      {
        value: "workspace.previews",
        label: "Previews",
        icon: EyeIcon,
        description: "Pinned workspace previews, for checking a change before it lands.",
        keywords: ["preview", "pin", "revision", "branch", "staff"],
        requires: "staff",
        needsWorkspace: true
      }
    ]
  }
];

/** Where a link opens: a section, and optionally one of its tabs. */
export interface SettingsTarget {
  section: SettingsSection;
  tab?: string;
}

/**
 * Ids that no longer name a page, and where each now lives. These are links people hold — in
 * emails already sent, in published `oxyc` versions, in bookmarks — so an entry is never
 * removed, only added. A key may name a tab too (`organization.api_tokens.policy`).
 *
 * Before the merge into nine pages (2026-12):
 * - `account.tokens`: Account → Personal access tokens, now a tab of API tokens.
 * - `organization.api_access`: Organization → API access, renamed API tokens. Its first tab
 *   was Service accounts, so that is where the old link lands.
 * - `workspace.api_keys`: Workspace → API tokens, a per-workspace list of tokens. Each org has
 *   one workspace, so the org's list is the same list.
 * - `workspace.secrets`: Workspace → Secrets, now filed under Developer.
 *
 * The merge: each page below became a tab or a block of the page it names.
 */
export const RENAMED_SECTIONS: Readonly<Record<string, SettingsTarget>> = {
  "account.tokens": { section: "organization.api_tokens", tab: "personal" },
  "organization.api_access": { section: "organization.api_tokens", tab: "service_accounts" },
  "workspace.api_keys": { section: "organization.api_tokens", tab: "all" },
  "workspace.secrets": { section: "organization.secrets" },

  "preferences.appearance": { section: "account.notifications", tab: "appearance" },
  "workspace.oxy_access": { section: "organization.general" },
  "workspace.members": { section: "organization.members", tab: "data_access" },
  "organization.teams": { section: "organization.members", tab: "teams" },
  "organization.app_access": { section: "organization.members", tab: "app_access" },
  "organization.roles": { section: "organization.members", tab: "roles" },
  "organization.crew": { section: "organization.locations", tab: "crew" },
  "organization.positions": { section: "organization.locations", tab: "positions" },
  "workspace.oltp": { section: "workspace.airhouse", tab: "app_database" },
  "workspace.databases": { section: "workspace.airhouse", tab: "external" },
  "workspace.apps": { section: "organization.integration", tab: "data_sources" },
  "workspace.connections": { section: "organization.integration", tab: "connected_apis" },
  // Policy is drawn on the All tokens tab now, under the list it governs.
  "organization.api_tokens.policy": { section: "organization.api_tokens", tab: "all" }
};

export interface NavVisibilityContext {
  /** `useRole().is.orgAdmin` — org owner or admin. */
  isOrgAdmin: boolean;
  /** `useRole().is.workspaceAdmin` — resolved workspace owner or admin. */
  isWorkspaceAdmin: boolean;
  /** `useCanUsePreviews()` — Oxy platform staff. Absent reads as not staff. */
  isStaff?: boolean;
  /**
   * `canUseFactory(workspace)` — whether the server lets the caller into
   * Oxygen Nexus here. Absent reads as allowed, like a response that predates
   * the field.
   */
  canUseFactory?: boolean;
  hasOrg: boolean;
  hasWorkspace: boolean;
  orgName?: string;
}

/**
 * Whether the caller clears one item's gate.
 *
 * Exported so the role-to-gate mapping can be asserted against a gated input directly.
 */
export function gateSatisfied(gate: NavGate | undefined, ctx: NavVisibilityContext): boolean {
  if (!gate) return true;
  if (gate === "staff") return !!ctx.isStaff;
  return gate === "orgAdmin" ? ctx.isOrgAdmin : ctx.isWorkspaceAdmin;
}

/** Whether the caller clears every condition on a page or a part. */
export function gatesPass(gates: NavGates, ctx: NavVisibilityContext): boolean {
  return (
    gateSatisfied(gates.requires, ctx) &&
    (!gates.requiresFactory || ctx.canUseFactory !== false) &&
    (!gates.needsOrg || ctx.hasOrg) &&
    (!gates.needsWorkspace || ctx.hasWorkspace)
  );
}

/** The parts of a page the caller may see, in order. A page without parts has none. */
export function visibleParts(item: NavItem, ctx: NavVisibilityContext): NavPart[] {
  return (item.parts ?? []).filter((part) => gatesPass(part, ctx));
}

/**
 * The settings nav the caller should actually see. Pure so the role→visibility
 * matrix can be asserted directly — it is the whole permission surface of the
 * page, and a wrong entry here is invisible until someone with that role
 * opens Settings.
 *
 * A page is shown when its own gates pass and, if it has parts, at least one part's do.
 * Groups left with no page are dropped, so a viewer never sees an empty heading.
 */
export function visibleNavGroups(ctx: NavVisibilityContext): VisibleNavGroup[] {
  return CLOUD_NAV.map((g) => ({
    ...g,
    subtitle: g.label === "Organization" ? ctx.orgName : undefined,
    items: g.items.filter((i) => gatesPass(i, ctx) && (!i.parts || visibleParts(i, ctx).length > 0))
  })).filter((g) => g.items.length > 0);
}

/** Every tab id a link may name on a page: its `tabs`, else its parts' ids. */
export function linkableTabs(item: NavItem): readonly string[] {
  return item.tabs ?? (item.parts ?? []).map((part) => part.id);
}

/** One nav item, flattened out of its group, for the filter and the active-section lookup. */
export interface FlatNavItem extends NavItem {
  group: string;
}

export function flattenNavGroups(groups: VisibleNavGroup[]): FlatNavItem[] {
  return groups.flatMap((g) => g.items.map((i) => ({ ...i, group: g.label })));
}

/**
 * The groups that match a filter query, keeping group order and dropping groups with no match.
 *
 * Matches the label, the group heading, the description and the item's `keywords`, so typing
 * "quiet hours" finds Preferences and "rotate" finds API tokens — neither word appears on
 * screen until you have already found the page. An empty query returns the groups unchanged.
 */
export function filterNavGroups(groups: VisibleNavGroup[], query: string): VisibleNavGroup[] {
  const q = query.trim().toLowerCase();
  if (!q) return groups;
  // Every word has to match something, so "token rotate" narrows rather than widens.
  const words = q.split(/\s+/);
  return groups
    .map((g) => ({
      ...g,
      items: g.items.filter((i) => {
        const haystack = [i.label, g.label, i.description ?? "", ...(i.keywords ?? [])]
          .join(" ")
          .toLowerCase();
        return words.every((w) => haystack.includes(w));
      })
    }))
    .filter((g) => g.items.length > 0);
}

/**
 * One section's nav entry, from the definitions rather than from what the viewer can
 * currently see. The page uses it for the title and description while the org, role and
 * workspace are still arriving — the visible nav is short on the first render of a cold load,
 * and a section is not nameless just because its gate has not resolved.
 */
export function navItemFor(section: string): NavItem | undefined {
  for (const group of CLOUD_NAV) {
    const found = group.items.find((i) => i.value === section);
    if (found) return found;
  }
  return undefined;
}
