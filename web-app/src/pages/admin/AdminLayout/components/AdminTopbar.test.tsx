// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import { AdminTopbar } from "./AdminTopbar";

vi.mock("./SystemStatus", () => ({ SystemStatus: () => null }));
vi.mock("./AdminIdentity", () => ({ AdminIdentity: () => null }));
vi.mock("./AdminSidebar", () => ({ AdminNavSheet: () => null }));
vi.mock("../../components/AdminEntitySearch", () => ({ AdminEntitySearch: () => null }));
vi.mock("@/components/settings/SettingsDialog/components/VersionBadge", () => ({
  VersionBadge: () => null
}));

afterEach(cleanup);

function Where() {
  return <output data-testid='where'>{useLocation().pathname}</output>;
}

describe("AdminTopbar", () => {
  /// `/admin` (the console's rollup) had no way in once the rail's head became its
  /// toggle: the breadcrumb's "Admin" is that way.
  it("links the breadcrumb's Admin to the console's home", () => {
    render(
      <MemoryRouter initialEntries={["/admin/feature-flags"]}>
        <TooltipProvider>
          <AdminTopbar title='Feature flags' group='access' />
        </TooltipProvider>
        <Routes>
          <Route path='*' element={<Where />} />
        </Routes>
      </MemoryRouter>
    );
    const home = screen.getByRole("link", { name: "Admin" });
    expect(home).toHaveAttribute("href", "/admin");
    fireEvent.click(home);
    expect(screen.getByTestId("where").textContent).toBe("/admin");
  });
});
