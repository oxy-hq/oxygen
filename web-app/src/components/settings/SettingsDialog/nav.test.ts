import { describe, expect, it } from "vitest";
import {
  CLOUD_NAV,
  filterNavGroups,
  flattenNavGroups,
  gateSatisfied,
  linkableTabs,
  type NavVisibilityContext,
  navItemFor,
  RENAMED_SECTIONS,
  visibleNavGroups,
  visibleParts
} from "./nav";

/**
 * The settings nav is the dialog's entire permission surface, and a wrong gate
 * is invisible until someone holding that exact role opens Settings. These
 * assert the matrix directly.
 */

const CLOUD_BASE: NavVisibilityContext = {
  isOrgAdmin: false,
  isWorkspaceAdmin: false,
  hasOrg: true,
  hasWorkspace: true,
  orgName: "Acme"
};

const sectionsFor = (ctx: Partial<NavVisibilityContext>): string[] =>
  visibleNavGroups({ ...CLOUD_BASE, ...ctx }).flatMap((g) => g.items.map((i) => i.value));

const groupsFor = (ctx: Partial<NavVisibilityContext>): string[] =>
  visibleNavGroups({ ...CLOUD_BASE, ...ctx }).map((g) => g.label);

/** The parts of one merged page the viewer would be shown. */
const partsFor = (section: string, ctx: Partial<NavVisibilityContext>): string[] => {
  const item = navItemFor(section);
  if (!item) throw new Error(`no such section: ${section}`);
  return visibleParts(item, { ...CLOUD_BASE, ...ctx }).map((p) => p.id);
};

const ADMIN = { isOrgAdmin: true, isWorkspaceAdmin: true };

describe("visibleNavGroups", () => {
  describe("a plain org member", () => {
    // The reported bug: a member was shown General (blank), Airhouse and API
    // Keys (denial states), because only 5 of 15 items carried a gate.
    it("sees only the pages they can actually use", () => {
      expect(sectionsFor({})).toEqual([
        // Theirs, whatever their role — which is why this group is first.
        "account.notifications",
        "workspace.activity_logs",
        // The roster, which any member reads.
        "organization.members",
        // Their own read-only `Reader` credential — see the note in nav.ts.
        "workspace.airhouse",
        // Their own personal access tokens; the admin tabs are gated inside.
        "organization.api_tokens"
      ]);
    });

    it("sees only the parts of a merged page that their old pages showed them", () => {
      // People: Members and Role overrides were open to a member; Teams, App access and
      // Roles were not.
      expect(partsFor("organization.members", {})).toEqual(["members", "data_access"]);
      // Data: Airhouse and App database were open to a member; Warehouse connections was not.
      expect(partsFor("workspace.airhouse", {})).toEqual(["warehouse", "app_database"]);
      // Integrations: every part needs an admin.
      expect(partsFor("organization.integration", {})).toEqual([]);
    });

    it("is not shown a page that renders a denial state", () => {
      const sections = sectionsFor({});
      for (const denied of [
        "organization.general",
        "organization.locations",
        "organization.secrets",
        "organization.integration"
      ]) {
        expect(sections).not.toContain(denied);
      }
    });

    it("lands on a page every role can open, before anything has loaded", () => {
      // Settings opens on the first visible item. It used to default to Organization →
      // General, which a member cannot see at all, so a member was opened onto a gated page
      // and bounced to whatever happened to follow it.
      for (const ctx of [
        {},
        { hasOrg: false, hasWorkspace: false },
        { hasWorkspace: false },
        ADMIN,
        { isStaff: true }
      ]) {
        expect(sectionsFor(ctx)[0], JSON.stringify(ctx)).toBe("account.notifications");
      }
    });

    it("keeps what is theirs before a workspace loads", () => {
      expect(groupsFor({ hasWorkspace: false })).toEqual([
        "You",
        "Organization",
        "Data & integrations"
      ]);
      expect(sectionsFor({ hasWorkspace: false })).toEqual([
        "account.notifications",
        "organization.members",
        // Personal tokens need no workspace: an org still being set up can mint one.
        "organization.api_tokens"
      ]);
      // Data access is the workspace's, so People shows the roster alone until it lands.
      expect(partsFor("organization.members", { hasWorkspace: false })).toEqual(["members"]);
    });

    it("offers their own tokens to anyone signed in, with no org or workspace loaded", () => {
      // A token belongs to its owner, not to a tenant: no role gates it, and it must be
      // reachable from the "you're not in an organization yet" state too.
      expect(sectionsFor({ hasOrg: false, hasWorkspace: false })).toEqual([
        "account.notifications",
        "organization.api_tokens"
      ]);
    });

    it("lists API tokens once, in a group that does not need an org", () => {
      for (const ctx of [{}, { hasOrg: false, hasWorkspace: false }]) {
        const holders = visibleNavGroups({ ...CLOUD_BASE, ...ctx }).filter((g) =>
          g.items.some((i) => i.value === "organization.api_tokens")
        );
        expect(
          holders.map((g) => g.label),
          JSON.stringify(ctx)
        ).toEqual(["Data & integrations"]);
      }
    });

    it("keeps Secrets out of an org with no workspace yet, whose routes it could not call", () => {
      expect(sectionsFor({ ...ADMIN, hasWorkspace: false })).not.toContain("organization.secrets");
    });

    it("never renders an empty group heading", () => {
      for (const group of visibleNavGroups(CLOUD_BASE)) {
        expect(group.items.length).toBeGreaterThan(0);
      }
    });
  });

  describe("the two authority axes", () => {
    // The load-bearing case. The backend resolves workspace access as
    // `max(org_derived_role, workspace_member_override)`, so this population
    // really exists — gating workspace-axis parts on org role would hide what
    // the server authorizes.
    it("grants workspace-axis pages and parts to an org member holding workspace admin", () => {
      const ctx = { isWorkspaceAdmin: true };
      const sections = sectionsFor(ctx);
      expect(sections).toContain("organization.secrets");
      expect(sections).toContain("workspace.airhouse");
      expect(sections).toContain("organization.integration");
      expect(partsFor("workspace.airhouse", ctx)).toContain("external");
      // Data sources and connected APIs are the workspace's; GitHub and Slack are the org's.
      expect(partsFor("organization.integration", ctx)).toEqual(["data_sources", "connected_apis"]);
    });

    it("withholds org-axis pages and parts from that same user", () => {
      const ctx = { isWorkspaceAdmin: true };
      // General carries Oxy staff access, the tenant's kill switch: org axis only.
      expect(sectionsFor(ctx)).not.toContain("organization.general");
      expect(sectionsFor(ctx)).not.toContain("organization.locations");
      expect(partsFor("organization.members", ctx)).toEqual(["members", "data_access"]);
    });

    it("gives an ordinary admin every page, in three groups", () => {
      // The shape nearly every real admin has: org admin derives workspace
      // admin server-side, so both flags arrive true together.
      expect(sectionsFor(ADMIN)).toEqual([
        "account.notifications",
        "workspace.activity_logs",
        "organization.general",
        "organization.members",
        "organization.locations",
        "workspace.airhouse",
        "organization.integration",
        "organization.secrets",
        "organization.api_tokens"
      ]);
      expect(groupsFor(ADMIN)).toEqual(["You", "Organization", "Data & integrations"]);
    });

    it("gives an ordinary admin every part of every merged page", () => {
      for (const item of CLOUD_NAV.flatMap((g) => g.items)) {
        if (!item.parts) continue;
        expect(partsFor(item.value, ADMIN), item.value).toEqual(item.parts.map((p) => p.id));
      }
    });

    it("grants org-axis pages and parts to an org admin", () => {
      const ctx = { isOrgAdmin: true };
      const sections = sectionsFor(ctx);
      expect(sections).toContain("organization.general");
      expect(sections).toContain("organization.locations");
      expect(sections).toContain("organization.integration");
      expect(partsFor("organization.members", ctx)).toEqual([
        "members",
        "teams",
        "app_access",
        "data_access"
      ]);
      expect(partsFor("organization.locations", ctx)).toEqual(["locations", "positions", "crew"]);
      expect(partsFor("organization.integration", ctx)).toEqual(["github_slack"]);
    });

    it("does not let org admin alone imply workspace admin", () => {
      // An org admin resolves to workspace admin server-side, so in practice
      // both flags arrive true together; the gate must still read the axis it
      // was given rather than inferring one from the other.
      expect(sectionsFor({ isOrgAdmin: true })).not.toContain("organization.secrets");
      expect(partsFor("workspace.airhouse", { isOrgAdmin: true })).not.toContain("external");
    });
  });

  describe("gates", () => {
    it("enforces both axes", () => {
      expect(gateSatisfied("orgAdmin", CLOUD_BASE)).toBe(false);
      expect(gateSatisfied("workspaceAdmin", CLOUD_BASE)).toBe(false);
      expect(gateSatisfied(undefined, CLOUD_BASE)).toBe(true);
    });

    it("hides a merged page when the viewer clears none of its parts", () => {
      // Integrations has no gate of its own; its parts carry them all.
      expect(sectionsFor({})).not.toContain("organization.integration");
      expect(sectionsFor({ isOrgAdmin: true, hasWorkspace: false })).toContain(
        "organization.integration"
      );
    });
  });

  describe("the staff axis", () => {
    // Previews are an Oxy-staff tool, never the customer's: no role inside the
    // tenant — not even owning the org — reaches them.
    it("hides Previews from every tenant role", () => {
      for (const ctx of [{}, { isWorkspaceAdmin: true }, ADMIN]) {
        expect(sectionsFor(ctx)).not.toContain("workspace.previews");
      }
      expect(gateSatisfied("staff", { ...CLOUD_BASE, ...ADMIN })).toBe(false);
    });

    it("shows Previews to Oxy staff in a group of its own, whatever their tenant role", () => {
      expect(sectionsFor({ isStaff: true })).toContain("workspace.previews");
      expect(sectionsFor({ isStaff: true, isOrgAdmin: true })).toContain("workspace.previews");
      expect(groupsFor({ isStaff: true })).toContain("Oxy staff");
      expect(groupsFor({})).not.toContain("Oxy staff");
    });

    it("keeps Previews out of an org with no workspace loaded", () => {
      expect(sectionsFor({ isStaff: true, hasWorkspace: false })).not.toContain(
        "workspace.previews"
      );
    });
  });

  describe("unloaded context", () => {
    it("drops the org-scoped items before the org resolves", () => {
      const sections = sectionsFor({ hasOrg: false });
      expect(sections).not.toContain("organization.members");
      expect(sections).not.toContain("organization.general");
      expect(groupsFor({ hasOrg: false })).not.toContain("Organization");
    });

    it("drops the workspace-scoped items before the workspace resolves", () => {
      const sections = sectionsFor({ isOrgAdmin: true, hasWorkspace: false });
      expect(sections).not.toContain("workspace.airhouse");
      expect(sections).not.toContain("workspace.activity_logs");
    });
  });
});

describe("the taxonomy itself", () => {
  const cloudItems = flattenNavGroups(visibleNavGroups({ ...CLOUD_BASE, ...ADMIN, isStaff: true }));

  it("is nine pages for the customer, and Previews for staff", () => {
    // It was 21 pages in 7 groups. A page added here should be one a reader cannot find
    // inside an existing page — add a part before adding a page.
    expect(cloudItems).toHaveLength(10);
  });

  it("names no group after the workspace", () => {
    // An org has exactly one workspace and no screen names it, so a group heading could
    // not tell a reader which of two groups held a thing.
    const groups = CLOUD_NAV.map((g) => g.label);
    expect(groups).not.toContain("Workspace");
  });

  it("gives every item a label of its own", () => {
    const labels = cloudItems.map((i) => i.label);
    expect(new Set(labels).size, labels.join(", ")).toBe(labels.length);
  });

  it("gives every item a description, because the shell renders one for every section", () => {
    for (const group of CLOUD_NAV) {
      for (const item of group.items) {
        expect(item.description, `${group.label} → ${item.label}`).toBeTruthy();
      }
    }
  });

  it("keeps descriptions to one short sentence", () => {
    for (const group of CLOUD_NAV) {
      for (const item of group.items) {
        const words = (item.description ?? "").split(/\s+/).length;
        expect(words, `${item.label}: ${words} words`).toBeLessThanOrEqual(20);
      }
    }
  });

  it("writes every label in sentence case", () => {
    const PROPER = new Set(["Oxygen", "Airhouse", "GitHub", "Slack", "Oxy", "Nexus"]);
    for (const item of cloudItems) {
      for (const word of item.label.split(" ").slice(1)) {
        if (PROPER.has(word) || word === word.toUpperCase()) continue;
        expect(word, `${item.label}`).toBe(word.toLowerCase());
      }
    }
  });

  it("labels every tab, since a tab bar cannot draw an unnamed one", () => {
    for (const item of CLOUD_NAV.flatMap((g) => g.items)) {
      if (item.layout !== "tabs") continue;
      for (const part of item.parts ?? [])
        expect(part.label, `${item.value}.${part.id}`).toBeTruthy();
    }
  });

  it("makes every part linkable", () => {
    for (const item of CLOUD_NAV.flatMap((g) => g.items)) {
      for (const part of item.parts ?? []) {
        expect(linkableTabs(item), `${item.value}.${part.id}`).toContain(part.id);
      }
    }
  });
});

describe("filterNavGroups", () => {
  const groups = visibleNavGroups({ ...CLOUD_BASE, ...ADMIN });
  const found = (q: string): string[] =>
    flattenNavGroups(filterNavGroups(groups, q)).map((i) => i.value);

  it("returns everything for an empty query", () => {
    expect(filterNavGroups(groups, "")).toEqual(groups);
    expect(filterNavGroups(groups, "   ")).toEqual(groups);
  });

  it("finds a page by a word that is nowhere on its label", () => {
    expect(found("quiet hours")).toEqual(["account.notifications"]);
    expect(found("rotate")).toEqual(["organization.api_tokens"]);
    expect(found("dark mode")).toEqual(["account.notifications"]);
    expect(found("snowflake")).toEqual(["workspace.airhouse"]);
    expect(found("kiosk")).toEqual(["organization.locations"]);
  });

  it("finds a merged page by the name of a page it took in", () => {
    // People who learned the old names still type them.
    expect(found("role overrides")).toEqual(["organization.members"]);
    expect(found("teams")).toEqual(["organization.members"]);
    expect(found("app database")).toEqual(["workspace.airhouse"]);
    expect(found("data sources")).toEqual(["organization.integration"]);
    expect(found("oxy staff access")).toEqual(["organization.general"]);
    expect(found("positions")).toEqual(["organization.locations"]);
  });

  it("narrows on every word rather than widening", () => {
    const token = found("token");
    expect(token.length).toBeGreaterThan(1);
    expect(found("token github")).toEqual(["organization.api_tokens"]);
  });

  it("ignores case and drops groups left with nothing", () => {
    expect(found("QUIET HOURS")).toEqual(["account.notifications"]);
    expect(filterNavGroups(groups, "zzzz")).toEqual([]);
  });
});

describe("parts that write the workspace's config are Nexus's", () => {
  /// A workspace admin of the customer's org the server will not let into
  /// Nexus would open each of these and meet a refusal; they are not offered.
  it("are hidden from a workspace admin the server does not let into Nexus", () => {
    const ctx = { ...ADMIN, canUseFactory: false };
    expect(sectionsFor(ctx)).not.toContain("organization.secrets");
    expect(partsFor("workspace.airhouse", ctx)).not.toContain("external");
    expect(partsFor("organization.integration", ctx)).not.toContain("connected_apis");
    // The rest of what a workspace admin has is untouched.
    expect(sectionsFor(ctx)).toContain("organization.api_tokens");
    expect(partsFor("organization.integration", ctx)).toContain("data_sources");
  });

  it("are shown to one the server lets in, and while the answer is absent", () => {
    for (const canUseFactory of [true, undefined]) {
      const ctx = { ...ADMIN, canUseFactory };
      expect(sectionsFor(ctx)).toContain("organization.secrets");
      expect(partsFor("workspace.airhouse", ctx)).toContain("external");
      expect(partsFor("organization.integration", ctx)).toContain("connected_apis");
    }
  });
});

describe("sections that moved", () => {
  const everySection = (): string[] => CLOUD_NAV.flatMap((g) => g.items.map((i) => i.value));

  it("sends every old id to a section the nav still has", () => {
    // An old id is a link someone holds: it must land on a real section, never on nothing.
    for (const [old, target] of Object.entries(RENAMED_SECTIONS)) {
      expect(everySection(), old).toContain(target.section);
      expect(everySection(), old).not.toContain(old);
    }
  });

  it("names only tabs the target section has", () => {
    for (const [old, target] of Object.entries(RENAMED_SECTIONS)) {
      if (!target.tab) continue;
      const item = navItemFor(target.section);
      expect(item && linkableTabs(item), old).toContain(target.tab);
    }
  });

  it("still opens every page the 21-page nav had", () => {
    // Every id below was a page before the merge. Emails, published `oxyc` versions and
    // bookmarks name them, so each is either still a page or redirected to the part that
    // took it over.
    for (const id of [
      "organization.general",
      "organization.members",
      "organization.teams",
      "organization.app_access",
      "organization.roles",
      "organization.crew",
      "organization.locations",
      "organization.positions",
      "organization.api_tokens",
      "organization.secrets",
      "organization.integration",
      "workspace.members",
      "workspace.databases",
      "workspace.previews",
      "workspace.airhouse",
      "workspace.oltp",
      "workspace.connections",
      "workspace.apps",
      "workspace.activity_logs",
      "workspace.oxy_access",
      "account.notifications",
      "preferences.appearance"
    ]) {
      expect(everySection().includes(id) || id in RENAMED_SECTIONS, id).toBe(true);
    }
  });
});
