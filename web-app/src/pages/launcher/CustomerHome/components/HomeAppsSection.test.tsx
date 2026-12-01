// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { CustomAppSummary } from "@/types/apps";
import { HomeAppsSection } from "./HomeAppsSection";

/**
 * Built-in apps (Oxy's catalog apps, installed in every org:
 * internal-docs/catalog-apps.md §2.6) are cards in "Your apps" with the org's own:
 * an icon for a cover, "Built in" for a line.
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
  it("puts built-in apps in the same grid as the org's own", () => {
    renderWith([card("ops", "Store ops"), card("people", "People", true)]);
    const grid = screen.getByTestId("launcher-app-grid");
    expect(within(grid).getByText("Store ops")).toBeTruthy();
    expect(within(grid).getByText("People")).toBeTruthy();
    expect(screen.queryByTestId("home-first-apps")).toBeNull();
  });

  it("draws a built-in's icon as its cover and says it is built in", () => {
    renderWith([card("ops", "Store ops"), card("people", "People", true)]);
    expect(screen.getByTestId("home-app-card-cover-people")).toBeTruthy();
    expect(screen.getByTestId("launcher-app-card-freshness-people").textContent).toBe("Built in");
    expect(screen.queryByTestId("home-app-card-cover-ops")).toBeNull();
    expect(screen.getByTestId("launcher-app-card-freshness-ops").textContent).toMatch(/^Updated/);
  });

  it("with nothing opened yet, lists the org's own apps first, then built-ins A to Z", () => {
    renderWith([
      card("zeta", "Zeta chat", true),
      card("ops", "Store ops"),
      card("people", "People", true),
      card("lease", "Lease desk")
    ]);
    const names = within(screen.getByTestId("launcher-app-grid"))
      .getAllByRole("link")
      .map((l) => l.textContent);
    expect(names).toEqual(["Store ops", "Lease desk", "People", "Zeta chat"]);
  });

  it("still says the org's own apps are coming when only built-ins are there", () => {
    renderWith([card("people", "People", true)]);
    expect(within(screen.getByTestId("launcher-app-grid")).getByText("People")).toBeTruthy();
    expect(screen.getByTestId("home-first-apps")).toBeTruthy();
  });

  it("shows only the empty state with no apps at all", () => {
    renderWith([]);
    expect(screen.queryByTestId("launcher-app-grid")).toBeNull();
    expect(screen.getByTestId("home-first-apps")).toBeTruthy();
  });
});
