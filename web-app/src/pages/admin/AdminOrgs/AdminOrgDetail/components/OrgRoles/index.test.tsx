// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cellSummary } from "@/components/roleMap/roleMapModel";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import type { AdminOrgDetail } from "@/services/api/adminTenants";
import type { OrgRoleMap } from "@/types/accessControl";
import { OrgRolesPage } from ".";

const roles = vi.hoisted(() => ({ current: {} as Record<string, unknown> }));

vi.mock("@/hooks/api/adminTenants/useAdminOrgs", () => ({
  useAdminOrgRoles: () => roles.current
}));

// The real model, with a counter on the one function every cell calls when it renders.
vi.mock("@/components/roleMap/roleMapModel", async (original) => {
  const model = await original<typeof import("@/components/roleMap/roleMapModel")>();
  return { ...model, cellSummary: vi.fn(model.cellSummary) };
});

const MAP: OrgRoleMap = {
  counts: { owners: 1, admins: 0, members: 2, crew: 4, teams: 1, apps: 2, restricted_apps: 1 },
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
      user_id: "u-sam",
      name: "Sam Ortiz",
      email: "sam@acme.test",
      kind: "member",
      org_role: "member",
      every_app_role: null,
      workspaces: [{ workspace_id: "w1", role: "member", source: "org" }],
      teams: [],
      apps: []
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
  people_total: 4
};

const DETAIL = { id: "o1", name: "Acme", slug: "acme" } as AdminOrgDetail;

const loaded = (data: OrgRoleMap) => ({ data, isPending: false, isError: false });

const renderPage = () =>
  render(
    <MemoryRouter>
      <TooltipProvider>
        <OrgRolesPage detail={DETAIL} memberHref={(id) => `/people/${id}`} />
      </TooltipProvider>
    </MemoryRouter>
  );

const cell = (user: string, app: string) =>
  screen.getByTestId(`admin-org-roles-cell-${user}-${app}`);

afterEach(() => {
  cleanup();
  vi.mocked(cellSummary).mockClear();
});

describe("OrgRolesPage", () => {
  it("leads with how many hold each role", () => {
    roles.current = loaded(MAP);
    renderPage();
    const strip = within(screen.getByTestId("admin-org-roles-kpis"));
    expect(strip.getByText("Owners")).toBeTruthy();
    expect(strip.getByText("4")).toBeTruthy();
    expect(strip.getByText("1 restricted")).toBeTruthy();
  });

  it("counts restricted apps over every app, not only the ones listed", () => {
    roles.current = loaded({
      ...MAP,
      apps_total: 2130,
      counts: { ...MAP.counts, apps: 2130, restricted_apps: 1020 }
    });
    renderPage();
    const strip = within(screen.getByTestId("admin-org-roles-kpis"));
    expect(strip.getByText("2,130")).toBeTruthy();
    expect(strip.getByText("1,020 restricted")).toBeTruthy();
  });

  it("states every cell: the role, and why", () => {
    roles.current = loaded(MAP);
    renderPage();
    expect(cell("u-owner", "payroll").getAttribute("aria-label")).toBe(
      "Olga Owner, Payroll: Admin. Owner"
    );
    expect(cell("u-dana", "payroll").getAttribute("aria-label")).toBe(
      "Dana Lee, Payroll: Admin. Team: Ops"
    );
    expect(cell("u-sam", "payroll").getAttribute("aria-label")).toBe(
      "Sam Ortiz, Payroll: No access"
    );
    expect(cell("u-sam", "handbook").getAttribute("aria-label")).toBe(
      "Sam Ortiz, Handbook: Member. Everyone in the org"
    );
    // Crew open an app only through a grant, never because it is org-wide.
    expect(cell("u-crew", "handbook").getAttribute("aria-label")).toBe(
      "Kiosk Kim, Handbook: Member. Direct"
    );
    expect(cell("u-crew", "payroll").getAttribute("aria-label")).toBe(
      "Kiosk Kim, Payroll: No access"
    );
  });

  it("draws a grant dark and an inherited role light", () => {
    roles.current = loaded(MAP);
    renderPage();
    const mark = (user: string, app: string) => cell(user, app).querySelector("[data-role]");
    expect(mark("u-dana", "payroll")?.getAttribute("data-granted")).toBe("true");
    expect(mark("u-owner", "payroll")?.getAttribute("data-granted")).toBeNull();
    expect(mark("u-owner", "payroll")?.getAttribute("data-role")).toBe("admin");
    expect(mark("u-sam", "handbook")?.getAttribute("data-role")).toBe("member");
    expect(mark("u-sam", "payroll")).toBeNull();
  });

  it("shows the org role, the workspace role and the teams beside each person", () => {
    roles.current = loaded(MAP);
    renderPage();
    const dana = within(screen.getByTestId("admin-org-roles-row-u-dana"));
    expect(dana.getByText("Member")).toBeTruthy();
    expect(dana.getByText("Admin")).toBeTruthy();
    expect(dana.getByLabelText("Raised on the workspace")).toBeTruthy();
    expect(dana.getByTitle("Ops")).toBeTruthy();
    expect(dana.getByRole("link").getAttribute("href")).toBe("/people/u-dana");
    // The console's own badge for an org role, not the bare word.
    const owner = within(screen.getByTestId("admin-org-roles-row-u-owner"));
    expect(owner.getByText("Org Owner")).toBeTruthy();
    const crew = within(screen.getByTestId("admin-org-roles-row-u-crew"));
    expect(crew.getAllByText("Crew").length).toBe(2);
  });

  it("links an app's name to its console", () => {
    roles.current = loaded(MAP);
    renderPage();
    expect(screen.getByTestId("admin-org-roles-app-payroll").getAttribute("href")).toBe(
      "/admin/apps/acme/payroll"
    );
    expect(screen.getByLabelText("Restricted")).toBeTruthy();
  });

  it("shows the reasons in one card for the cell under the pointer", () => {
    roles.current = loaded(MAP);
    renderPage();
    expect(screen.queryByTestId("admin-org-roles-card")).toBeNull();
    fireEvent.mouseOver(cell("u-dana", "payroll"));
    const card = within(screen.getByTestId("admin-org-roles-card"));
    expect(card.getByText("Dana Lee · Payroll")).toBeTruthy();
    expect(card.getByText("Admin")).toBeTruthy();
    expect(card.getByText("Team: Ops")).toBeTruthy();
    fireEvent.mouseOver(screen.getByText("Sam Ortiz"));
    expect(screen.queryByTestId("admin-org-roles-card")).toBeNull();
  });

  it("moves the card without drawing the grid again", () => {
    roles.current = loaded(MAP);
    renderPage();
    const drawn = vi.mocked(cellSummary).mock.calls.length;
    expect(drawn).toBe(MAP.people.length * MAP.apps.length);
    fireEvent.mouseOver(cell("u-dana", "payroll"));
    fireEvent.mouseOver(cell("u-dana", "payroll").firstElementChild as Element);
    fireEvent.mouseOver(cell("u-sam", "handbook"));
    fireEvent.mouseOver(screen.getByText("Sam Ortiz"));
    expect(screen.queryByTestId("admin-org-roles-card")).toBeNull();
    expect(vi.mocked(cellSummary).mock.calls.length).toBe(drawn);
  });

  it("narrows the rows to the people who match", () => {
    roles.current = loaded(MAP);
    renderPage();
    fireEvent.change(screen.getByTestId("admin-org-roles-search"), { target: { value: "dana" } });
    expect(screen.getByTestId("admin-org-roles-row-u-dana")).toBeTruthy();
    expect(screen.queryByTestId("admin-org-roles-row-u-sam")).toBeNull();
    expect(screen.getByTestId("admin-org-roles-count").textContent).toBe("1 match in 4 · 2 apps");
  });

  it("says when the server cut the people or the apps", () => {
    roles.current = loaded({ ...MAP, people_total: 1204, apps_total: 130 });
    renderPage();
    expect(screen.getByTestId("admin-org-roles-count").textContent).toBe(
      "4 of 1,204 people · 2 of 130 apps"
    );
  });

  it("draws 100 rows and offers the rest", () => {
    const many = Array.from({ length: 130 }, (_, i) => ({
      ...MAP.people[2],
      user_id: `u-${i}`,
      name: `Person ${i}`
    }));
    roles.current = loaded({ ...MAP, people: many, people_total: 130 });
    renderPage();
    expect(screen.queryByTestId("admin-org-roles-row-u-100")).toBeNull();
    const more = screen.getByTestId("admin-org-roles-more");
    expect(more.textContent).toBe("Show 30 more");
    fireEvent.click(more);
    expect(screen.getByTestId("admin-org-roles-row-u-129")).toBeTruthy();
    expect(screen.queryByTestId("admin-org-roles-more")).toBeNull();
  });

  it("says nobody is here for an org with no members, and still counts", () => {
    roles.current = loaded({ ...MAP, people: [], people_total: 0 });
    renderPage();
    expect(screen.getByText("No members yet")).toBeTruthy();
    expect(screen.queryByTestId("admin-org-roles-matrix")).toBeNull();
    expect(screen.getByTestId("admin-org-roles-kpis")).toBeTruthy();
  });

  it("tells a failed read from an empty org", () => {
    roles.current = { data: undefined, isPending: false, isError: true, error: new Error("boom") };
    renderPage();
    expect(screen.queryByText("No members yet")).toBeNull();
    expect(screen.getByTestId("admin-async-error")).toBeTruthy();
    expect(screen.queryByTestId("admin-org-roles-kpis")).toBeNull();
  });
});
