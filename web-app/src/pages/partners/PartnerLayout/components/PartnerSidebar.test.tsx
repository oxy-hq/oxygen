// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it } from "vitest";
import type { PartnerCapabilities } from "@/types/auth";
import type { MyPartner } from "@/types/partners";
import { PartnerConsoleContext } from "../../context";
import { PartnerSidebar } from "./PartnerSidebar";

/**
 * The partner console's rail is the product rail (`ToggleRail`), as the admin console's
 * is: the partner's name over its entries, only the entries its ceiling allows, and real
 * links that stay in the app on a plain click.
 */

const partner = (caps: Partial<PartnerCapabilities>): MyPartner => ({
  partner_id: "p1",
  slug: "acme",
  name: "Acme Consulting",
  org_count: 3,
  capabilities: { manage_apps: false, view_audit: false, ...caps } as PartnerCapabilities
});

function Where() {
  return <span data-testid='where'>{useLocation().pathname}</span>;
}

function renderAt(path: string, caps: Partial<PartnerCapabilities>) {
  const active = partner(caps);
  return render(
    <MemoryRouter initialEntries={[path]}>
      <PartnerConsoleContext.Provider value={{ partners: [active], active, select: () => {} }}>
        <PartnerSidebar open onToggle={() => {}} />
        <Routes>
          <Route path='*' element={<Where />} />
        </Routes>
      </PartnerConsoleContext.Provider>
    </MemoryRouter>
  );
}

afterEach(cleanup);

describe("PartnerSidebar", () => {
  it("is the product rail, its entries under the partner's name", () => {
    renderAt("/partners", { manage_apps: true, view_audit: true });
    expect(screen.getByTestId("shell-rail")).toBeTruthy();
    const group = screen.getByRole("group", { name: "Acme Consulting" });
    expect(group.textContent).toContain("Clients");
    expect(group.textContent).toContain("Activity");
  });

  it("shows only what the partner's ceiling allows", () => {
    renderAt("/partners", {});
    expect(screen.queryByText("Custom apps")).toBeNull();
    expect(screen.queryByText("Activity")).toBeNull();
    expect(screen.getByText("Team")).toBeTruthy();
  });

  it("marks Clients current only on its own page, not under every partner route", () => {
    renderAt("/partners/team", {});
    expect(screen.getByRole("link", { name: "Team" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("link", { name: "Clients" }).getAttribute("aria-current")).toBeNull();
  });

  it("navigates in the app on a plain click", () => {
    renderAt("/partners", {});
    fireEvent.click(screen.getByRole("link", { name: "Team" }));
    expect(screen.getByTestId("where").textContent).toBe("/partners/team");
  });
});
