// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import { AdminTopbar, PAGE_BAR_MIN_WIDTH } from "./AdminTopbar";

vi.mock("./SystemStatus", () => ({ SystemStatus: () => null }));
vi.mock("./AdminIdentity", () => ({ AdminIdentity: () => null }));
vi.mock("./AdminSidebar", () => ({ AdminNavSheet: () => null }));
vi.mock("../../components/AdminEntitySearch", () => ({ AdminEntitySearch: () => null }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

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

  /// jsdom lays nothing out, so the widths the top bar reads are stubbed: the header's
  /// own, and the slot's room against what is in it.
  describe("where a page's bar goes", () => {
    let header = 0;
    let slotOverflow = 0;
    let resized: () => void = () => {};

    function renderBar(onPageBarTarget: (t: HTMLElement | null) => void) {
      vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (
        this: HTMLElement
      ) {
        return this.tagName === "HEADER" ? header : 0;
      });
      vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (
        this: HTMLElement
      ) {
        return this.dataset.testid === "admin-topbar-page-bar" ? slotOverflow : 0;
      });
      vi.stubGlobal(
        "ResizeObserver",
        class {
          constructor(cb: () => void) {
            resized = cb;
          }
          observe() {}
          disconnect() {}
        }
      );
      render(
        <MemoryRouter initialEntries={["/admin/compiles"]}>
          <TooltipProvider>
            <AdminTopbar
              title='Compile revisions'
              group='health'
              onPageBarTarget={onPageBarTarget}
            />
          </TooltipProvider>
        </MemoryRouter>
      );
      return screen.getByTestId("admin-topbar-page-bar");
    }

    it("hands the layout its slot when the top bar is wide enough", () => {
      header = 1200;
      slotOverflow = 0;
      const target = vi.fn();
      const slot = renderBar(target);
      expect(target).toHaveBeenLastCalledWith(slot);
    });

    it("keeps the bar in the page below the floor", () => {
      header = PAGE_BAR_MIN_WIDTH - 1;
      slotOverflow = 0;
      const target = vi.fn();
      renderBar(target);
      expect(target).not.toHaveBeenCalledWith(expect.any(HTMLElement));
    });

    /// Compiles' bar ran under the console's own controls with the rail open: a bar that
    /// overflows goes back to its row, and returns only once the top bar has grown by
    /// what it lacked, not on the next pixel (which would flap it in and out).
    it("sends an overflowing bar back, and takes it in again only once it fits", () => {
      header = 1200;
      slotOverflow = 0;
      const target = vi.fn();
      const slot = renderBar(target);
      expect(target).toHaveBeenLastCalledWith(slot);

      slotOverflow = 100;
      act(() => resized());
      expect(target).toHaveBeenLastCalledWith(null);

      slotOverflow = 0;
      header = 1250;
      act(() => resized());
      expect(target).toHaveBeenLastCalledWith(null);

      header = 1300;
      act(() => resized());
      expect(target).toHaveBeenLastCalledWith(slot);
    });
  });
});
