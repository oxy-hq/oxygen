import { describe, expect, it } from "vitest";
import type { OrgRoleMapApp, OrgRoleMapPerson } from "@/services/api/adminTenants";
import {
  cellOf,
  cellSummary,
  filterPeople,
  reasonsFor,
  shownOf,
  teamNames,
  workspaceRole
} from "./roleMapModel";

const person = (over: Partial<OrgRoleMapPerson> = {}): OrgRoleMapPerson => ({
  user_id: "u1",
  name: "Dana Lee",
  email: "dana@acme.test",
  kind: "member",
  org_role: "member",
  every_app_role: null,
  workspaces: [{ workspace_id: "w1", role: "member", source: "org" }],
  teams: [],
  apps: [],
  ...over
});

const app = (over: Partial<OrgRoleMapApp> = {}): OrgRoleMapApp => ({
  id: "a1",
  slug: "roster",
  name: "Roster",
  visibility: "members",
  member_role: null,
  ...over
});

const open = app({ id: "a2", name: "Handbook", visibility: "org", member_role: "member" });

describe("reasonsFor", () => {
  it("gives a plain member nothing on a restricted app and membership on an org-wide one", () => {
    expect(reasonsFor(person(), app())).toEqual([]);
    expect(reasonsFor(person(), open).map((v) => v.kind)).toEqual(["open"]);
  });

  it("lists officer, open, then grants, in the server's order", () => {
    const owner = person({
      org_role: "owner",
      every_app_role: "admin",
      apps: [
        {
          app_id: "a2",
          via: [
            { kind: "direct", role: "member" },
            { kind: "team", team_id: "t1", team_name: "Ops", role: "admin" }
          ]
        }
      ]
    });
    expect(reasonsFor(owner, open).map((v) => v.kind)).toEqual([
      "officer",
      "open",
      "direct",
      "team"
    ]);
    expect(reasonsFor(owner, app()).map((v) => v.kind)).toEqual(["officer"]);
  });

  it("never opens an org-wide app to a crew worker without a grant", () => {
    const crew = person({ kind: "frontline", org_role: null, workspaces: [] });
    expect(reasonsFor(crew, open)).toEqual([]);
    const granted = {
      ...crew,
      apps: [{ app_id: "a2", via: [{ kind: "direct", role: "member" }] }]
    };
    expect(reasonsFor(granted as OrgRoleMapPerson, open).map((v) => v.kind)).toEqual(["direct"]);
  });
});

describe("cellOf", () => {
  it("takes the strongest role and says whether a grant is among the reasons", () => {
    expect(cellOf(person(), app())).toEqual({ role: null, via: [], granted: false });
    expect(cellOf(person(), open)).toMatchObject({ role: "member", granted: false });
    const teamAdmin = person({
      apps: [
        { app_id: "a2", via: [{ kind: "team", team_id: "t1", team_name: "Ops", role: "admin" }] }
      ]
    });
    expect(cellOf(teamAdmin, open)).toMatchObject({ role: "admin", granted: true });
    expect(cellOf(person({ every_app_role: "admin", org_role: "admin" }), app())).toMatchObject({
      role: "admin",
      granted: false
    });
  });
});

describe("cellSummary", () => {
  it("names the role and every reason, with each reason's role when they differ", () => {
    expect(cellSummary(person(), app())).toBe("Dana Lee, Roster: No access");
    expect(cellSummary(person(), open)).toBe("Dana Lee, Handbook: Member. Everyone in the org");
    const teamAdmin = person({
      apps: [
        { app_id: "a2", via: [{ kind: "team", team_id: "t1", team_name: "Ops", role: "admin" }] }
      ]
    });
    expect(cellSummary(teamAdmin, open)).toBe(
      "Dana Lee, Handbook: Admin. Everyone in the org (member), Team: Ops (admin)"
    );
    const owner = person({ org_role: "owner", every_app_role: "admin" });
    expect(cellSummary(owner, app())).toBe("Dana Lee, Roster: Admin. Owner");
  });
});

describe("workspaceRole", () => {
  it("reads the role and marks one a workspace row raised", () => {
    expect(workspaceRole(person())).toEqual({ label: "Member", raised: false });
    const raised = person({
      workspaces: [{ workspace_id: "w1", role: "admin", source: "override" }]
    });
    expect(workspaceRole(raised)).toEqual({ label: "Admin", raised: true });
    expect(workspaceRole(person({ workspaces: [] }))).toBeNull();
  });

  it("takes the strongest of several workspaces", () => {
    const two = person({
      workspaces: [
        { workspace_id: "w1", role: "member", source: "org" },
        { workspace_id: "w2", role: "admin", source: "override" }
      ]
    });
    expect(workspaceRole(two)).toEqual({ label: "Admin", raised: true });
  });
});

describe("lists", () => {
  const teams = [
    { id: "t1", name: "Finance", members: 3 },
    { id: "t2", name: "Ops", members: 2 }
  ];

  it("names a person's teams in the map's order", () => {
    expect(teamNames(person({ teams: ["t2", "t1"] }), teams)).toEqual(["Finance", "Ops"]);
    expect(teamNames(person(), teams)).toEqual([]);
  });

  it("filters by name or address, ignoring case and outer spaces", () => {
    const people = [
      person(),
      person({ user_id: "u2", name: "Sam Ortiz", email: "sam@acme.test" }),
      person({ user_id: "u3", name: "Kiosk 4", email: null, kind: "frontline" })
    ];
    expect(filterPeople(people, "  ").length).toBe(3);
    expect(filterPeople(people, " DANA ").map((p) => p.user_id)).toEqual(["u1"]);
    expect(filterPeople(people, "sam@").map((p) => p.user_id)).toEqual(["u2"]);
    expect(filterPeople(people, "nobody")).toEqual([]);
  });

  it("says when the server cut a list", () => {
    expect(shownOf(12, 12)).toBe("12");
    expect(shownOf(500, 1204)).toBe("500 of 1,204");
  });
});
