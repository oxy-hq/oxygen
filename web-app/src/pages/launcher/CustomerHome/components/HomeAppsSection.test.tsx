// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { CustomAppSummary } from "@/types/apps";
import { HomeAppsSection } from "./HomeAppsSection";

/**
 * Built-in apps (Oxy's catalog apps, installed in every org) sit in their own
 * "Built in" row below the org's own apps, so a new org's home is never empty
 * (internal-docs/catalog-apps.md §2.6).
 */

const card = (id: string, name: string, builtIn = false): CustomAppSummary => ({
  id,
  slug: id,
  name,
  org_slug: "acme",
  url: `/customer-apps/acme/${id}/`,
  published_at: "2026-07-30T00:00:00Z",
  visibility: "org",
  built_in: builtIn
});

const renderWith = (apps: CustomAppSummary[]) =>
  render(<HomeAppsSection apps={apps} recent={[]} phone={false} orgName='Acme' />);

afterEach(cleanup);

describe("HomeAppsSection", () => {
  it("renders built-in apps in their own row below your apps", () => {
    renderWith([card("ops", "Store ops"), card("people", "People", true)]);
    const own = screen.getByTestId("launcher-app-grid");
    const builtIn = screen.getByTestId("built-in-app-grid");
    expect(within(own).queryByText("People")).toBeNull();
    expect(within(own).getByText("Store ops")).toBeTruthy();
    expect(within(builtIn).getByText("People")).toBeTruthy();
    expect(screen.getByText("Built in")).toBeTruthy();
    // Below: the built-in row follows the org's own apps in the document.
    expect(own.compareDocumentPosition(builtIn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("shows the empty state and the built-in row for an org with only built-ins", () => {
    renderWith([card("people", "People", true)]);
    expect(screen.queryByTestId("launcher-app-grid")).toBeNull();
    expect(screen.getByTestId("home-first-apps")).toBeTruthy();
    expect(within(screen.getByTestId("built-in-app-grid")).getByText("People")).toBeTruthy();
  });

  it("draws no built-in row when the org has none", () => {
    renderWith([card("ops", "Store ops")]);
    expect(screen.queryByTestId("built-in-app-grid")).toBeNull();
  });
});
