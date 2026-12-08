// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PlatformCapability } from "@/types/auth";
import { ADMIN_TONE } from "../../../components/adminTone";
import { AdminNavSheet, AdminSidebar } from ".";

// The rail's workspace-health badge used to fetch for every staff member, so an App
// Operator — never shown Workspace health, 403'd by its endpoint — got "You don't have
// permission to do this." on every admin page. The fetch now follows the rail entry.
const user = vi.hoisted(() => ({
  value: { is_owner: false, platform_capabilities: [] as PlatformCapability[] }
}));
const healthCalls = vi.hoisted(() => [] as Array<{ enabled?: boolean }>);
const health = vi.hoisted(() => ({
  value: undefined as { workspaces: { status: string }[] } | undefined
}));

vi.mock("@/hooks/api/users/useCurrentUser", () => ({ default: () => ({ data: user.value }) }));
vi.mock("@/hooks/api/workspaceHealth/useWorkspaceHealth", () => ({
  useWorkspaceHealth: (options: { enabled?: boolean } = {}) => {
    healthCalls.push(options);
    return { data: health.value };
  }
}));
vi.mock("./components/Footer", () => ({ Footer: () => null }));
const prefetched = vi.hoisted(() => ({ routes: [] as string[] }));
vi.mock("@/hooks/api/customApps/usePrefetchAdminRoute", () => ({
  usePrefetchAdminRoute: () => (to: string) =>
    to === "/admin/apps" ? () => prefetched.routes.push(to) : undefined
}));

/** Where the router is, so a test can tell an SPA hop from a page load. */
function Where() {
  const location = useLocation();
  return <output data-testid='where'>{location.pathname + location.search}</output>;
}

function renderAs(
  isOwner: boolean,
  capabilities: PlatformCapability[],
  open = true,
  at = "/admin/apps"
) {
  user.value = { is_owner: isOwner, platform_capabilities: capabilities };
  render(
    <MemoryRouter initialEntries={[at]}>
      <AdminSidebar open={open} onToggle={() => {}} />
      <Routes>
        <Route path='*' element={<Where />} />
      </Routes>
    </MemoryRouter>
  );
  return healthCalls.map((c) => c.enabled);
}

/** A verdict written a minute ago: current. Staleness has its own case. */
const fresh = (status: string) => ({
  status,
  checked_at: new Date(Date.now() - 60_000).toISOString(),
  interval_secs: 3600
});

describe("AdminSidebar's workspace-health badge", () => {
  beforeEach(() => {
    cleanup();
    healthCalls.length = 0;
    health.value = undefined;
  });

  it("never fetches for an App Operator, who is not shown Workspace health", () => {
    const enabled = renderAs(false, ["manage_apps", "develop_apps"]);
    expect(enabled.length).toBeGreaterThan(0);
    expect(enabled.every((e) => e === false)).toBe(true);
  });

  it("fetches for staff holding operate_platform, and for the owner", () => {
    expect(renderAs(false, ["operate_platform"]).every((e) => e === true)).toBe(true);
    healthCalls.length = 0;
    expect(renderAs(true, []).every((e) => e === true)).toBe(true);
  });

  it("counts the workspaces that are not healthy, in the danger tone once one is unhealthy", () => {
    health.value = {
      workspaces: [fresh("healthy"), fresh("degraded"), fresh("unhealthy")]
    };
    renderAs(true, []);
    const count = screen.getByTestId("workspace-health-nav-badge");
    expect(count.textContent).toBe("2");
    // The console's status vocabulary (`ADMIN_TONE.danger`), not a palette of the rail's.
    const classes = count.className.split(" ");
    expect(classes).toEqual(expect.arrayContaining([ADMIN_TONE.danger.bg, ADMIN_TONE.danger.text]));
    expect(classes).not.toContain(ADMIN_TONE.warn.text);
    // Said once, in words, with its plural.
    expect(screen.getByRole("link", { name: "Workspace health, 2 workspaces need attention" }));
  });

  it("says one workspace in the singular", () => {
    health.value = { workspaces: [fresh("degraded")] };
    renderAs(true, []);
    expect(screen.getByRole("link", { name: "Workspace health, 1 workspace needs attention" }));
  });

  it("counts a stale verdict, but never as a current outage", () => {
    // Prod, 2026-12-02: thirteen verdicts frozen since July/August, one "unhealthy".
    health.value = {
      workspaces: [
        fresh("healthy"),
        { status: "unhealthy", checked_at: "2026-08-03T16:04:53Z", interval_secs: 3600 },
        { status: "healthy", checked_at: "2026-08-31T10:24:36Z", interval_secs: 3600 }
      ]
    };
    renderAs(true, []);
    const count = screen.getByTestId("workspace-health-nav-badge");
    expect(count.textContent).toBe("2");
    expect(count.className.split(" ")).toContain(ADMIN_TONE.warn.text);
  });

  it("shows a dot, not the number, on the closed rail", () => {
    health.value = { workspaces: [fresh("degraded")] };
    renderAs(true, [], false);
    expect(screen.queryByTestId("workspace-health-nav-badge")).toBeNull();
    expect(screen.getByTestId("workspace-health-nav-badge-dot").className.split(" ")).toContain(
      ADMIN_TONE.warn.dot
    );
  });
});

describe("AdminSidebar's entries", () => {
  beforeEach(() => {
    cleanup();
    health.value = undefined;
  });

  it("are the product rail's, grouped under the console's headings", () => {
    renderAs(true, []);
    expect(screen.getByTestId("shell-rail")).toBeTruthy();
    expect(screen.getByRole("group", { name: "Health" })).toBeTruthy();
    expect(screen.getByRole("group", { name: "Access" })).toBeTruthy();
  });

  it("are real links that open in a new tab, while a plain click stays in the app", () => {
    renderAs(true, []);
    const flags = screen.getByRole("link", { name: "Feature flags" });
    expect(flags.getAttribute("href")).toBe("/admin/feature-flags");

    // A click meant for a new tab is the browser's: the router does not move.
    fireEvent.click(flags, { metaKey: true });
    expect(screen.getByTestId("where").textContent).toBe("/admin/apps");

    fireEvent.click(flags);
    expect(screen.getByTestId("where").textContent).toBe("/admin/feature-flags");
    expect(screen.getByRole("link", { name: "Feature flags" }).getAttribute("aria-current")).toBe(
      "page"
    );
  });

  it("start loading their page when the pointer or focus reaches them", () => {
    prefetched.routes = [];
    renderAs(true, []);
    fireEvent.pointerEnter(screen.getByRole("link", { name: "Custom apps" }));
    fireEvent.focus(screen.getByRole("link", { name: "Custom apps" }));
    // An entry with nothing to warm does nothing.
    fireEvent.pointerEnter(screen.getByRole("link", { name: "Feature flags" }));
    expect(prefetched.routes).toEqual(["/admin/apps", "/admin/apps"]);
  });
});

describe("AdminSidebar on the Airhouse monitoring pages", () => {
  beforeEach(() => {
    cleanup();
    health.value = undefined;
  });

  it.each([
    "/admin/airhouse/stats",
    "/admin/airhouse/stats/tenants",
    "/admin/airhouse/stats/tenants/oxy-ws-acme",
    "/admin/airhouse/stats/activity?view=slow"
  ])("keeps Airhouse stats current on %s, and not the warehouses list", (at) => {
    renderAs(true, [], true, at);
    const current = (name: string) =>
      screen.getByRole("link", { name }).getAttribute("aria-current");
    expect(current("Airhouse stats")).toBe("page");
    expect(current("Airhouse warehouses")).toBeNull();
  });
});

describe("AdminNavSheet", () => {
  beforeEach(() => {
    cleanup();
    health.value = undefined;
  });

  /// The rail's phone form. Its entries are in-page links too, and a tap on one used to
  /// do nothing: the page stayed and so did the drawer.
  it("goes to the entry tapped and closes", async () => {
    user.value = { is_owner: true, platform_capabilities: [] };
    render(
      <MemoryRouter initialEntries={["/admin/apps"]}>
        <AdminNavSheet />
        <Routes>
          <Route path='*' element={<Where />} />
        </Routes>
      </MemoryRouter>
    );
    fireEvent.click(screen.getByTestId("nav-sheet-trigger"));
    fireEvent.click(screen.getByRole("link", { name: "Feature flags" }));
    expect(screen.queryByTestId("nav-sheet")).toBeNull();
    await waitFor(() =>
      expect(screen.getByTestId("where").textContent).toBe("/admin/feature-flags")
    );
  });
});
