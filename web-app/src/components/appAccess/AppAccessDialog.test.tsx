// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AccessScope } from "@/hooks/api/appAccess";
import { AppAccessDialog } from "./AppAccessDialog";

/**
 * One look in every console that opens it (the home's gear, settings, admin and the
 * partner console): the reference design, as reference-app `HomeAccess.tsx` draws it.
 */

const audience = vi.hoisted(() => ({
  current: {
    status: "success",
    data: {
      visibility: "org",
      total: 2,
      truncated: false,
      people: [
        {
          user_id: "u1",
          name: "Ada Owner",
          email: "ada@x.io",
          kind: "member",
          org_role: "owner",
          app_role: "admin",
          via: [{ kind: "officer", role: "admin" }]
        },
        {
          user_id: "u2",
          name: "Cam Crew",
          email: null,
          kind: "frontline",
          org_role: null,
          app_role: "member",
          via: [{ kind: "team", team_id: "t1", team_name: "Client Delivery", role: "member" }]
        }
      ]
    }
  } as { status: string; data: unknown }
}));

const saved = vi.hoisted(() => ({
  current: { app_id: "a1", visibility: "org", grants: [] as unknown[] }
}));

vi.mock("@/hooks/api/appAccess", () => ({
  useAppAccess: () => ({
    data: saved.current,
    isFetching: false,
    isError: false
  }),
  hasAudience: (scope: { kind: string }) => scope.kind === "org" || scope.kind === "admin",
  useAppAudience: () => audience.current,
  useGrantableTeams: () => ({ data: [] }),
  useGrantablePeople: () => ({ data: [], isError: false }),
  useSetAppAccess: () => ({ mutateAsync: vi.fn(), isPending: false })
}));

const renderDialog = (scope: AccessScope = { kind: "org", orgId: "org-1" }) =>
  render(
    <AppAccessDialog open onOpenChange={() => {}} scope={scope} appId='a1' appName='Store Ops' />
  );

afterEach(() => {
  cleanup();
  audience.current = { ...audience.current, status: "success" };
  saved.current = { app_id: "a1", visibility: "org", grants: [] };
});

describe("AppAccessDialog", () => {
  it("draws the reference design: capitalised labels, a brand Save, the title alone", () => {
    renderDialog();
    expect(screen.getByText("Visibility").className).toContain("uppercase");
    expect(screen.getByTestId("app-access-save").className).toContain("bg-brand");
    expect(screen.getByTestId("app-access-cancel").className).toContain("bg-btn-surface");
    expect(
      screen.getByRole("heading", { name: "Who can open Store Ops" }).querySelector("svg")
    ).toBeNull();
  });

  it("puts the chosen visibility on the selected fill, the other on the tile", () => {
    renderDialog();
    const chosen = screen.getByTestId("app-access-visibility-org").closest("label");
    const other = screen.getByTestId("app-access-visibility-members").closest("label");
    expect(chosen?.className).toContain("bg-row-selected");
    expect(other?.className).not.toContain("bg-row-selected");
    expect(other?.className).toContain("bg-field");
  });

  it("lists who can open the app, with a Crew person and how each gets in", () => {
    renderDialog();
    expect(screen.getByTestId("app-access-audience-count").textContent).toBe("2 people");
    const owner = screen.getByTestId("app-access-audience-person-u1");
    expect(owner.textContent).toContain("Ada Owner");
    expect(owner.textContent).toContain("Owner");
    const crew = screen.getByTestId("app-access-audience-person-u2");
    expect(crew.textContent).toContain("Crew");
    expect(crew.textContent).toContain("Team: Client Delivery");
    expect(screen.getByTestId("app-access-audience-staff").textContent).toBe(
      "Oxy staff who support this org can also open it."
    );
  });

  it("shows the real saved total where the old estimate was", () => {
    saved.current = {
      app_id: "a1",
      visibility: "members",
      grants: [
        { kind: "user", id: "u1", role: "member", name: "Ada", email: null, member_count: null }
      ]
    };
    renderDialog();
    expect(screen.getByTestId("app-access-reach").textContent).toBe("Reaches 2 people");
    expect(screen.queryByText(/about/)).toBeNull();
  });

  it("draws no audience section on the partner door", () => {
    renderDialog({ kind: "partner", partnerId: "p1", orgId: "org-1" });
    expect(screen.queryByTestId("app-access-audience")).toBeNull();
  });

  it("says a failed load failed, not that nobody can open it", () => {
    audience.current = { ...audience.current, status: "error" };
    renderDialog();
    expect(screen.getByTestId("app-access-audience-error")).toBeVisible();
    expect(screen.queryByTestId("app-access-audience-list")).toBeNull();
  });

  it("labels the list as saved access only once the form has unsaved changes", () => {
    saved.current = {
      app_id: "a1",
      visibility: "members",
      grants: [
        { kind: "user", id: "u1", role: "member", name: "Ada", email: null, member_count: null }
      ]
    };
    renderDialog();
    expect(screen.queryByTestId("app-access-audience-saved")).toBeNull();
    fireEvent.click(screen.getByTestId("app-access-visibility-org"));
    expect(screen.getByTestId("app-access-audience-saved").textContent).toBe("Saved access:");
    expect(screen.getByTestId("app-access-reach").textContent).toBe(
      "Saved access reaches 2 people"
    );
  });
});
