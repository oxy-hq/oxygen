// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { DelegationBound } from "@/hooks/api/access/useDelegationBound";
import type { AppAdmin } from "@/types/access";

const mutate = vi.hoisted(() => vi.fn());
vi.mock("@/hooks/api/access/useAppAdmins", () => ({
  useAppAdmins: () => ({ data: [] }),
  useCreateAppAdmin: () => ({ mutate, isPending: false })
}));
// The labels and summaries come from the server's catalog, not from this page.
vi.mock("@/hooks/api/access/useAccessCatalog", () => {
  const roles = {
    app_operator: [
      "App Operator",
      "Ships and develops custom apps. No orgs, members, or infrastructure."
    ],
    global_admin: ["Global Admin", "The whole admin console except this page."]
  } as Record<string, [string, string]>;
  return {
    useRoleCopy: () => ({
      label: (id: string) => roles[id]?.[0] ?? id,
      summary: (id: string) => roles[id]?.[1] ?? ""
    })
  };
});
vi.mock("@/hooks/api/adminTenants", () => ({
  useDrainedAdminOrgs: () => ({
    orgs: [],
    isLoading: false,
    isDraining: false,
    isIncomplete: false,
    error: null,
    refetch: vi.fn()
  })
}));

import { GrantForm } from "./GrantForm";

const bound = (issuableRoles: DelegationBound["issuableRoles"]): DelegationBound => ({
  canGrant: true,
  issuableRoles,
  scopeAll: true,
  scopeOrgIds: []
});

afterEach(() => {
  cleanup();
  mutate.mockClear();
  vi.useRealTimers();
});

describe("GrantForm", () => {
  // What a role grants is the consequence of pressing Grant, so it is on the form, not
  // behind a hover: this is the most privileged form in the admin console.
  it("says on the form what the chosen role grants", () => {
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator", "global_admin"])} />);
    const blurb = screen.getByTestId("admin-app-admins-role-blurb");
    expect(blurb).toBeVisible();
    expect(blurb.textContent).toMatch(/Ships and develops custom apps/);
  });

  it("explains a missing Global Admin option behind the ⓘ, only when it is missing", () => {
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator"])} />);
    expect(screen.getByTestId("admin-app-admins-role-note")).toBeInTheDocument();
    cleanup();
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator", "global_admin"])} />);
    expect(screen.queryByTestId("admin-app-admins-role-note")).toBeNull();
  });

  // Only the Date is faked: the form's controls use timers of their own.
  const pinNow = () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date("2026-12-20T12:00:00.000Z"));
  };

  const fillEmail = () =>
    fireEvent.change(screen.getByTestId("admin-app-admins-email-input"), {
      target: { value: "a@example.com" }
    });

  it("sends the chosen expiry with the grant", () => {
    pinNow();
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator", "global_admin"])} />);
    fillEmail();
    fireEvent.change(screen.getByTestId("admin-grant-expiry-date"), {
      target: { value: "2027-01-05" }
    });
    fireEvent.click(screen.getByTestId("admin-app-admins-submit"));
    expect(mutate).toHaveBeenCalledTimes(1);
    expect(mutate.mock.calls[0][0]).toMatchObject({
      email: "a@example.com",
      expires_at: new Date(2027, 0, 5, 23, 59, 59).toISOString()
    });
  });

  it("sends null when no expiry is chosen, which clears one", () => {
    pinNow();
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator"])} />);
    fillEmail();
    fireEvent.click(screen.getByTestId("admin-app-admins-submit"));
    expect(mutate.mock.calls[0][0].expires_at).toBeNull();
  });

  const stored = (expires_at: string): AppAdmin => ({
    id: "g-1",
    email: "a@example.com",
    granted_by: null,
    created_at: "2026-12-19T14:03:00.000Z",
    updated_at: "2026-12-19T14:03:00.000Z",
    role: "app_operator",
    scope_all: true,
    scope_org_ids: [],
    capabilities: [],
    can_manage: true,
    expires_at
  });

  it("leaves a stored expiry out of an edit that did not change it", () => {
    pinNow();
    // Made with "7 days": mid-afternoon, not the end of its day.
    const editing = stored("2026-12-26T14:03:00.000Z");
    render(<GrantForm editing={editing} onCancel={vi.fn()} bound={bound(["app_operator"])} />);
    fireEvent.click(screen.getByTestId("admin-app-admins-submit"));
    expect(mutate).toHaveBeenCalledTimes(1);
    expect(mutate.mock.calls[0][0].expires_at).toBeUndefined();
  });

  it("sends a new end once the operator changes the date of an edit", () => {
    pinNow();
    const editing = stored("2026-12-26T14:03:00.000Z");
    render(<GrantForm editing={editing} onCancel={vi.fn()} bound={bound(["app_operator"])} />);
    fireEvent.change(screen.getByTestId("admin-grant-expiry-date"), {
      target: { value: "2027-01-05" }
    });
    fireEvent.click(screen.getByTestId("admin-app-admins-submit"));
    expect(mutate.mock.calls[0][0].expires_at).toBe(new Date(2027, 0, 5, 23, 59, 59).toISOString());
  });

  it("refuses a date that has passed, and says so", () => {
    pinNow();
    render(<GrantForm onCancel={vi.fn()} bound={bound(["app_operator"])} />);
    fillEmail();
    fireEvent.change(screen.getByTestId("admin-grant-expiry-date"), {
      target: { value: "2026-12-01" }
    });
    expect(screen.getByTestId("admin-grant-expiry-error")).toBeVisible();
    expect(screen.getByTestId("admin-app-admins-submit")).toBeDisabled();
  });
});
