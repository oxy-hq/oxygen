// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OrgRoleMap } from "@/types/accessControl";
import type { Organization } from "@/types/organization";
import RolesSection, { rolesSummary } from ".";

const roles = vi.hoisted(() => ({
  current: {} as Record<string, unknown>,
  asked: [] as [string, boolean][]
}));

vi.mock("@/hooks/api/appAccess", () => ({
  useOrgRoleMap: (orgId: string, enabled: boolean) => {
    roles.asked.push([orgId, enabled]);
    return roles.current;
  }
}));

// The dialog is its own component with its own tests; here only what it is opened on.
vi.mock("@/components/appAccess", async (original) => ({
  ...(await original<typeof import("@/components/appAccess")>()),
  AppAccessDialog: ({
    open,
    appId,
    appName,
    scope
  }: {
    open: boolean;
    appId: string | null;
    appName: string;
    scope: { kind: string; orgId?: string };
  }) =>
    open ? (
      <div data-testid='access-dialog'>
        {scope.kind}:{scope.orgId}:{appId}:{appName}
      </div>
    ) : null
}));

const MAP: OrgRoleMap = {
  counts: { owners: 1, admins: 0, members: 2, crew: 1, teams: 1, apps: 2, restricted_apps: 1 },
  workspaces: [{ id: "w1", name: "Main" }],
  teams: [{ id: "t1", name: "Ops", members: 1 }],
  apps: [
    { id: "a1", slug: "handbook", name: "Handbook", visibility: "org", member_role: "member" },
    { id: "a2", slug: "payroll", name: "Payroll", visibility: "members", member_role: null }
  ],
  apps_total: 2,
  people: [
    {
      user_id: "u-owner",
      name: "Olga Owner",
      email: "olga@acme.test",
      kind: "member",
      org_role: "owner",
      every_app_role: "admin",
      workspaces: [{ workspace_id: "w1", role: "owner", source: "org" }],
      teams: [],
      apps: []
    },
    {
      user_id: "u-dana",
      name: "Dana Lee",
      email: "dana@acme.test",
      kind: "member",
      org_role: "member",
      every_app_role: null,
      workspaces: [{ workspace_id: "w1", role: "admin", source: "override" }],
      teams: ["t1"],
      apps: [
        {
          app_id: "a2",
          via: [{ kind: "team", team_id: "t1", team_name: "Ops", role: "admin" }]
        }
      ]
    },
    {
      user_id: "u-crew",
      name: "Kiosk Kim",
      email: null,
      kind: "frontline",
      org_role: null,
      every_app_role: null,
      workspaces: [],
      teams: [],
      apps: [{ app_id: "a1", via: [{ kind: "direct", role: "member" }] }]
    }
  ],
  people_total: 3
};

const ORG = { id: "o1", name: "Acme", slug: "acme" } as Organization;

const loaded = (data: OrgRoleMap) => ({ data, isPending: false, isError: false });

const renderSection = (viewerRole: "owner" | "admin" | "member" = "admin") =>
  render(
    <MemoryRouter>
      <RolesSection org={ORG} viewerRole={viewerRole} />
    </MemoryRouter>
  );

afterEach(() => {
  cleanup();
  roles.asked = [];
});

describe("Settings, Roles", () => {
  it("leads with how many hold each role, zeros left out", () => {
    roles.current = loaded(MAP);
    renderSection();
    expect(screen.getByTestId("org-roles-summary").textContent).toBe(
      "1 owner · 2 members · 1 crew · 1 team · 2 apps, 1 restricted"
    );
    expect(rolesSummary({ ...MAP, counts: { ...MAP.counts, admins: 2, restricted_apps: 0 } })).toBe(
      "1 owner · 2 admins · 2 members · 1 crew · 1 team · 2 apps"
    );
  });

  it("counts restricted apps over every app, not only the ones listed", () => {
    // The server lists at most 100 apps; the count is its own, of all of them.
    expect(
      rolesSummary({
        ...MAP,
        apps_total: 2130,
        counts: { ...MAP.counts, apps: 2130, restricted_apps: 1020 }
      })
    ).toBe("1 owner · 2 members · 1 crew · 1 team · 2,130 apps, 1,020 restricted");
  });

  it("draws the grid with each cell's role and reason", () => {
    roles.current = loaded(MAP);
    renderSection();
    expect(screen.getByTestId("org-roles-cell-u-dana-payroll").getAttribute("aria-label")).toBe(
      "Dana Lee, Payroll: Admin. Team: Ops"
    );
    expect(screen.getByTestId("org-roles-cell-u-crew-payroll").getAttribute("aria-label")).toBe(
      "Kiosk Kim, Payroll: No access"
    );
  });

  it("names the workspace role as data access, in the words the override page uses", () => {
    roles.current = loaded(MAP);
    renderSection();
    expect(screen.getByRole("columnheader", { name: "Data access" })).toBeTruthy();
    expect(screen.queryByRole("columnheader", { name: "Workspace" })).toBeNull();
    const dana = within(screen.getByTestId("org-roles-row-u-dana"));
    expect(dana.getByLabelText("Raised by a role override")).toBeTruthy();
    expect(dana.getByText("Member")).toBeTruthy();
    const owner = within(screen.getByTestId("org-roles-row-u-owner"));
    expect(owner.getAllByText("Owner").length).toBe(2);
  });

  it("links nobody: a person is a name, and the staff console is not an org's page", () => {
    roles.current = loaded(MAP);
    renderSection();
    expect(screen.queryAllByRole("link")).toEqual([]);
    expect(screen.getByText("Dana Lee")).toBeTruthy();
  });

  it("opens an app's access from its name", () => {
    roles.current = loaded(MAP);
    renderSection();
    expect(screen.queryByTestId("access-dialog")).toBeNull();
    fireEvent.click(screen.getByTestId("org-roles-app-payroll"));
    expect(screen.getByTestId("access-dialog").textContent).toBe("org:o1:a2:Payroll");
  });

  it("asks only for an owner or an admin, and tells a member why not", () => {
    roles.current = { data: undefined, isPending: true, isError: false };
    renderSection("member");
    expect(roles.asked).toEqual([["o1", false]]);
    expect(screen.getByText(/organization owner or admin/)).toBeTruthy();
    expect(screen.queryByText("Loading roles")).toBeNull();
    cleanup();
    roles.asked = [];
    renderSection("owner");
    expect(roles.asked).toEqual([["o1", true]]);
    expect(screen.getByText("Loading roles")).toBeTruthy();
  });

  it("tells a failed read from an empty org", () => {
    roles.current = { data: undefined, isPending: false, isError: true };
    renderSection();
    expect(screen.getByText(/Couldn't load roles/)).toBeTruthy();
    expect(screen.queryByText("No members yet")).toBeNull();
    cleanup();
    roles.current = loaded({ ...MAP, people: [], people_total: 0 });
    renderSection();
    expect(screen.getByText("No members yet")).toBeTruthy();
    expect(screen.queryByTestId("org-roles-matrix")).toBeNull();
  });
});
