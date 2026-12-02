import { describe, expect, it } from "vitest";
import type { AdminOrgMeta } from "@/services/api/adminTenants";
import {
  legacyOrgHref,
  legacyUserHref,
  orgFilterChips,
  orgFleetSummary,
  orgsInOrder,
  partnersMatching,
  reachesTenantsBrowser,
  readTenantSelection,
  standaloneOrgPageHref,
  tenantHref,
  tenantPath,
  workspaceHref,
  workspaceProblem
} from "./tenantBrowserModel";

const org = (name: string, over: Partial<AdminOrgMeta> = {}): AdminOrgMeta => ({
  id: name.toLowerCase(),
  name,
  slug: name.toLowerCase(),
  created_at: "2026-01-01T00:00:00Z",
  member_count: 2,
  workspace_count: 1,
  owner_email: null,
  partner: null,
  is_partner: false,
  ...over
});

const acme = { id: "acme", name: "Acme Consulting", slug: "acme" };
const FLEET = [
  org("globex", { partner: acme }),
  org("Initech"),
  org("Acme Consulting", { is_partner: true }),
  org("umbrella", { member_count: 0 }),
  org("Northwind", { partner: acme })
];

const sel = (url: string) => readTenantSelection(new URLSearchParams(url));
const parse = (href: string) => Object.fromEntries(new URL(href, "http://x").searchParams);

describe("readTenantSelection", () => {
  it("defaults to the organizations list with nothing selected", () => {
    expect(sel("")).toMatchObject({ type: "orgs", id: null, page: "overview", item: null });
  });

  it("reads an org's page and the workspace under it", () => {
    expect(sel("type=orgs&id=o1&page=workspaces&item=w1")).toMatchObject({
      id: "o1",
      page: "workspaces",
      item: "w1"
    });
  });

  it("drops an item under a page that has no items", () => {
    expect(sel("type=orgs&id=o1&page=activity&item=w1").item).toBeNull();
  });

  it("drops an item with no org", () => {
    expect(sel("type=orgs&page=members&item=u1").item).toBeNull();
  });

  it("reads the old scrolling page's ?section= as the page", () => {
    expect(sel("type=orgs&id=o1&section=compiles").page).toBe("compiles");
  });

  it("falls back to the overview for a page that does not exist", () => {
    expect(sel("type=orgs&id=o1&page=billing").page).toBe("overview");
  });

  it("holds an old ?type=workspaces link for resolving, selecting nothing yet", () => {
    expect(sel("type=workspaces&id=w1")).toMatchObject({
      type: "orgs",
      id: null,
      legacyWorkspace: "w1"
    });
  });

  it("keeps the partner filter on the org list only", () => {
    expect(sel("type=orgs&partner=p1").partner).toBe("p1");
    expect(sel("type=users&partner=p1").partner).toBeNull();
  });
});

describe("tenantHref", () => {
  it("round-trips through readTenantSelection", () => {
    const link = {
      type: "orgs" as const,
      id: "o1",
      page: "members" as const,
      item: "u1",
      query: "glo",
      filter: "managed"
    };
    expect(sel(tenantHref(link).split("?")[1])).toMatchObject(link);
  });

  it("leaves the overview out of an org's link", () => {
    expect(parse(tenantHref({ type: "orgs", id: "o1", page: "overview" }))).toEqual({
      type: "orgs",
      id: "o1"
    });
  });

  it("never writes a page or item without the org it belongs to", () => {
    expect(parse(tenantHref({ type: "orgs", page: "members", item: "u1" }))).toEqual({
      type: "orgs"
    });
  });

  it("puts a workspace under its org's Workspaces page and carries its tab", () => {
    expect(parse(workspaceHref("o1", "w1", "health"))).toEqual({
      type: "orgs",
      id: "o1",
      page: "workspaces",
      item: "w1",
      tab: "health"
    });
  });
});

describe("old links", () => {
  it("lands /admin/orgs/:id?section= on that page", () => {
    expect(parse(legacyOrgHref("o1", "?section=oltp"))).toEqual({
      type: "orgs",
      id: "o1",
      page: "oltp"
    });
  });

  it("lands the tabbed page's ?tab= too", () => {
    expect(parse(legacyOrgHref("o1", "?tab=settings")).page).toBe("settings");
  });

  it("lands a bare org link on its overview", () => {
    expect(parse(legacyOrgHref("o1", ""))).toEqual({ type: "orgs", id: "o1" });
  });

  it("lands /admin/users/:id on the users list with that user open", () => {
    expect(parse(legacyUserHref("u1"))).toEqual({ type: "users", id: "u1" });
  });
});

describe("orgsInOrder", () => {
  const none = { query: "", filter: null, partner: null };

  it("lists customer orgs only, alphabetical whatever the case", () => {
    expect(orgsInOrder(FLEET, none).map((o) => o.name)).toEqual([
      "globex",
      "Initech",
      "Northwind",
      "umbrella"
    ]);
  });

  it("narrows by the filter box, the chip and the partner together", () => {
    expect(orgsInOrder(FLEET, { ...none, query: "o" }).map((o) => o.name)).toEqual([
      "globex",
      "Northwind"
    ]);
    expect(orgsInOrder(FLEET, { ...none, filter: "direct" }).map((o) => o.name)).toEqual([
      "Initech",
      "umbrella"
    ]);
    expect(orgsInOrder(FLEET, { ...none, filter: "empty" }).map((o) => o.name)).toEqual([
      "umbrella"
    ]);
    expect(orgsInOrder(FLEET, { ...none, partner: "acme", query: "north" })).toHaveLength(1);
  });

  it("points at a partner the filter box matched, which the column does not list", () => {
    expect(partnersMatching(FLEET, "acme").map((o) => o.name)).toEqual(["Acme Consulting"]);
    expect(partnersMatching(FLEET, "")).toEqual([]);
  });
});

describe("orgFilterChips", () => {
  it("offers only chips that select a proper subset", () => {
    expect(orgFilterChips(FLEET, null).map((c) => [c.id, c.count])).toEqual([
      ["managed", 2],
      ["direct", 2],
      ["empty", 1]
    ]);
  });

  it("drops a chip that selects every org or none", () => {
    const direct = [org("a"), org("b")];
    // Every org is direct and none is managed or empty: no chip narrows anything.
    expect(orgFilterChips(direct, null)).toEqual([]);
  });

  it("keeps the active chip even when it selects nothing, so it can be turned off", () => {
    const direct = [org("a"), org("b")];
    expect(orgFilterChips(direct, "managed").map((c) => c.id)).toEqual(["managed"]);
  });
});

describe("orgFleetSummary", () => {
  it("counts customers apart from partners", () => {
    expect(orgFleetSummary(FLEET)).toEqual({ total: 4, managed: 2, empty: 1, partners: 1 });
  });
});

describe("workspaceProblem", () => {
  it("tones what is wrong and leaves what is not", () => {
    expect(workspaceProblem("failed")).toEqual({ label: "failed", tone: "danger" });
    expect(workspaceProblem("cloning")?.tone).toBe("warn");
    expect(workspaceProblem("ready")).toBeNull();
    // A repository that is not an Oxy project is not a fault.
    expect(workspaceProblem("not_oxy_project")).toBeNull();
  });
});

describe("tenantPath", () => {
  it("walks Organizations › org › page › item, the last one not a link", () => {
    const path = tenantPath(sel("type=orgs&id=o1&page=workspaces&item=w1&q=glo"), {
      entity: "Globex",
      item: "Globex Analytics"
    });
    expect(path.map((s) => s.label)).toEqual([
      "Organizations",
      "Globex",
      "Workspaces",
      "Globex Analytics"
    ]);
    expect(path.at(-1)?.to).toBeUndefined();
    // Every step up is a link, and keeps the filter the column was showing.
    for (const step of path.slice(0, -1)) expect(parse(step.to as string).q).toBe("glo");
    expect(parse(path[2].to as string)).toMatchObject({ id: "o1", page: "workspaces" });
    expect(parse(path[2].to as string).item).toBeUndefined();
  });

  it("stops at the org on its overview", () => {
    expect(tenantPath(sel("type=orgs&id=o1"), { entity: "Globex" }).map((s) => s.label)).toEqual([
      "Organizations",
      "Globex"
    ]);
  });

  it("names a user under Users", () => {
    const path = tenantPath(sel("type=users&id=u1"), { entity: "Maya" });
    expect(path.map((s) => s.label)).toEqual(["Users", "Maya"]);
    expect(parse(path[0].to as string)).toEqual({ type: "users" });
  });
});

describe("reachesTenantsBrowser", () => {
  it("lets an owner and anyone holding an org, partner or member capability in", () => {
    expect(reachesTenantsBrowser({ isOwner: true, capabilities: [] })).toBe(true);
    expect(reachesTenantsBrowser({ isOwner: false, capabilities: ["manage_members"] })).toBe(true);
  });

  it("keeps an App Operator out, so their old links draw the page instead", () => {
    expect(
      reachesTenantsBrowser({ isOwner: false, capabilities: ["manage_apps", "develop_apps"] })
    ).toBe(false);
  });
});

describe("standaloneOrgPageHref", () => {
  it("keeps an operator on the old route, the page as ?section=", () => {
    expect(standaloneOrgPageHref("o1", "overview")).toBe("/admin/orgs/o1");
    expect(standaloneOrgPageHref("o1", "compiles")).toBe("/admin/orgs/o1?section=compiles");
  });
});
