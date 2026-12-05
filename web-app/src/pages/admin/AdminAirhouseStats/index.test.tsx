// @vitest-environment jsdom

import { cleanup, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { stats } from "./legacy/fixtures";
import { overview } from "./monitorFixtures";
import { renderMonitor, serve } from "./monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");
vi.mock("@/services/api/airhouseStats", () => ({
  getAirhouseStats: vi.fn(async () => (await import("./legacy/fixtures")).stats())
}));

afterEach(cleanup);

const legacy = () =>
  overview({
    api: "legacy",
    traffic: null,
    series: null,
    history: null,
    findings: [],
    sources: {
      fleet: { state: "ok", reason: null },
      pods: { state: "unsupported", reason: null },
      history: { state: "unsupported", reason: null }
    }
  });

describe("An Airhouse that predates the monitoring API", () => {
  it("shows the earlier report at the root, under one line saying so", async () => {
    serve({ overview: legacy() });
    renderMonitor();
    expect((await screen.findByTestId("admin-airhouse-monitor-legacy")).textContent).toBe(
      "This Airhouse predates the monitoring API. Showing the earlier report."
    );
    expect(await screen.findByTestId("admin-airhouse-stats-kpis")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-stats-tenants")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-nav")).toBeNull();
    expect(stats().tenants).toHaveLength(1);
  });

  it.each([
    "/admin/airhouse/stats/tenants",
    "/admin/airhouse/stats/activity",
    "/admin/airhouse/stats/tenants/oxy-ws-acme"
  ])("sends %s to the root", async (path) => {
    serve({ overview: legacy() });
    renderMonitor(path);
    expect(await screen.findByTestId("admin-airhouse-monitor-legacy")).toBeTruthy();
    expect(screen.getByTestId("location").textContent).toBe("/admin/airhouse/stats");
  });
});

describe("The console's frame", () => {
  it("sends an address it has no page for to the overview", async () => {
    serve();
    renderMonitor("/admin/airhouse/stats/nowhere");
    await screen.findByTestId("admin-airhouse-monitor-attention");
    expect(screen.getByTestId("location").textContent).toBe("/admin/airhouse/stats");
  });

  it("says Airhouse is not configured, with no nav", async () => {
    serve({ overview: overview({ configured: false, api: null, version: null, findings: [] }) });
    renderMonitor();
    expect(await screen.findByTestId("admin-airhouse-monitor-not-configured")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-nav")).toBeNull();
  });

  it("marks the page it is on in the nav, on every address", async () => {
    serve();
    renderMonitor("/admin/airhouse/stats/activity");
    await screen.findByTestId("admin-airhouse-monitor-nav");
    const current = (id: string) =>
      screen.getByTestId(`admin-airhouse-monitor-nav-${id}`).getAttribute("aria-current");
    expect(current("activity")).toBe("page");
    expect(current("overview")).toBeNull();
  });
});
