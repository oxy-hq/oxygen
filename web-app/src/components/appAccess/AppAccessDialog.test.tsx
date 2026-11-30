// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppAccessDialog } from "./AppAccessDialog";

/**
 * One look in every console that opens it (the home's gear, settings, admin and the
 * partner console): the reference design, as reference-app `HomeAccess.tsx` draws it.
 */

vi.mock("@/hooks/api/appAccess", () => ({
  useAppAccess: () => ({
    data: { app_id: "a1", visibility: "org", grants: [] },
    isFetching: false,
    isError: false
  }),
  useGrantableTeams: () => ({ data: [] }),
  useGrantablePeople: () => ({ data: [], isError: false }),
  useSetAppAccess: () => ({ mutateAsync: vi.fn(), isPending: false })
}));

const renderDialog = () =>
  render(
    <AppAccessDialog
      open
      onOpenChange={() => {}}
      scope={{ kind: "org", orgId: "org-1" }}
      appId='a1'
      appName='Store Ops'
    />
  );

afterEach(cleanup);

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
});
