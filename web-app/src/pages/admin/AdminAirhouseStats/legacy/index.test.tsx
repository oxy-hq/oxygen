// @vitest-environment jsdom

import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import type { AirhouseStats } from "@/services/api/airhouseStats";
import { counters, stats, tenant } from "./fixtures";

const useAirhouseStats = vi.fn();
vi.mock("@/hooks/api/airhouse/useAdminAirhouseStats", () => ({
  useAirhouseStats: () => useAirhouseStats()
}));

import { LegacyAirhouseStats as AdminAirhouseStats } from "./index";

const mount = (data: AirhouseStats) => {
  useAirhouseStats.mockReturnValue({
    data,
    isPending: false,
    isError: false,
    isFetching: false,
    error: null,
    refetch: vi.fn()
  });
  render(
    <MemoryRouter initialEntries={["/admin/airhouse/stats"]}>
      <TooltipProvider>
        <AdminAirhouseStats />
      </TooltipProvider>
    </MemoryRouter>
  );
};

afterEach(cleanup);

describe("AdminAirhouseStats", () => {
  it("is named by the rail and leads with the numbers", () => {
    mount(stats());
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Airhouse stats");
    expect(screen.getByTestId("admin-airhouse-stats-kpis-stored-value").textContent).toBe(
      "1.2 KiB"
    );
    expect(screen.queryByTestId("admin-airhouse-stats-sources")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-stats-events")).toBeNull();
    expect(screen.getByTestId("admin-airhouse-stats-runs-empty")).toBeTruthy();
  });

  it("says a deployment has no Airhouse instead of drawing empty tables", () => {
    mount(stats({ configured: false, tenants: [], data_planes: [] }));
    expect(screen.getByTestId("admin-airhouse-stats-not-configured")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-stats-kpis")).toBeNull();
  });

  it("names a read that failed and leaves its numbers as dashes", () => {
    const s = stats();
    mount(
      stats({
        fleet: { ...s.fleet, tier: null, live_files: null, backlog_files: null },
        sources: {
          ...s.sources,
          health: { state: "unavailable", reason: "Airhouse answered 503: pool timed out" }
        },
        tenants: [tenant({ health: null, compaction: null })]
      })
    );
    const notice = screen.getByTestId("admin-airhouse-stats-source-health");
    expect(notice.textContent).toContain("File health not read.");
    expect(notice.textContent).toContain("pool timed out");
    expect(screen.getByTestId("admin-airhouse-stats-kpis-health-value").textContent).toBe("—");
  });

  // A history that was not read is not a history with no runs, and nobody
  // checked for a stall: the 2026-12-03 failure must not read as an all-clear.
  it("says the maintenance history was not read instead of 0 stalled and no runs", () => {
    const s = stats();
    const failed = {
      state: "unavailable" as const,
      reason: "Airhouse answered 503: pool timed out"
    };
    mount(
      stats({
        fleet: { ...s.fleet, stalled: null },
        sources: { ...s.sources, runs: failed, events: failed },
        tenants: [tenant({ compaction: null })]
      })
    );
    expect(screen.getByTestId("admin-airhouse-stats-kpis-compaction-value").textContent).toBe("—");
    expect(screen.getByTestId("admin-airhouse-stats-runs-not-read").textContent).toContain(
      "Maintenance runs not read. Airhouse answered 503: pool timed out"
    );
    expect(screen.queryByTestId("admin-airhouse-stats-runs-empty")).toBeNull();
    expect(screen.getByTestId("admin-airhouse-stats-events-not-read")).toBeTruthy();
  });

  it("opens a tenant to show who writes to it and what compaction last did", async () => {
    const t = tenant();
    mount(
      stats({
        tenants: [
          tenant({
            tenant_id: "pokehouse",
            workspace_name: "prod",
            org_name: "Poke House",
            compaction: t.compaction && {
              ...t.compaction,
              stalled: true,
              last_stop_reason: "Stalled",
              last_merged_at: null,
              runs_without_merge: 16
            }
          })
        ]
      })
    );
    const row = screen.getByTestId("admin-airhouse-stats-tenant-pokehouse");
    expect(row.textContent).toContain("Poke House / prod");
    expect(row.textContent).toContain("compaction stalled");
    expect(row.textContent).toContain("none in 4 runs");
    expect(screen.queryByTestId("admin-airhouse-stats-tenant-detail-pokehouse")).toBeNull();

    await userEvent.click(row);
    const detail = screen.getByTestId("admin-airhouse-stats-tenant-detail-pokehouse");
    expect(detail.textContent).toContain("Stalled");
    expect(detail.textContent).toContain("16 of 4");
    expect(
      within(detail).getByTestId("admin-airhouse-stats-schemas-pokehouse").textContent
    ).toContain("orders");
  });

  it("shows the pods, and a pod that did not answer as that", () => {
    mount(
      stats({
        data_planes: [
          {
            name: "analytics",
            host: "dp-analytics:8080",
            error: null,
            pods: [
              {
                address: "10.0.0.1:8080",
                error: null,
                counters: counters({ connections_active: 160, connections_rejected: 25 })
              },
              { address: "10.0.0.2:8080", error: "no answer from Airhouse", counters: null }
            ]
          },
          { name: "serving", host: "dp:8080", error: "no such host", pods: [] }
        ]
      })
    );
    const up = screen.getByTestId("admin-airhouse-stats-pod-analytics-10.0.0.1:8080");
    expect(up.textContent).toContain("25 connections refused");
    expect(up.textContent).toContain("160");
    expect(
      screen.getByTestId("admin-airhouse-stats-pod-analytics-10.0.0.2:8080").textContent
    ).toContain("no answer");
    expect(screen.getByTestId("admin-airhouse-stats-pool-serving-error").textContent).toContain(
      "no such host"
    );
  });

  it("says the pods are not read when the deployment does not name them", () => {
    const s = stats();
    mount(
      stats({
        data_planes: [],
        sources: {
          ...s.sources,
          data_planes: { state: "not_configured", reason: "AIRHOUSE_DP_STATS_HOSTS is not set" }
        }
      })
    );
    expect(screen.getByTestId("admin-airhouse-stats-data-planes-empty")).toBeTruthy();
    // Not a failure, so not in the list of failed reads.
    expect(screen.queryByTestId("admin-airhouse-stats-sources")).toBeNull();
    // And no queries column of dashes.
    expect(screen.getByTestId("admin-airhouse-stats-tenants").textContent).not.toContain("Queries");
  });

  it("marks a maintenance run that merged nothing", () => {
    const run = {
      tenant_id: "pokehouse",
      workspace_name: "prod",
      started_at: "2026-12-03T17:30:00Z",
      duration_ms: 496_000,
      units_planned: 0,
      units_committed: 0,
      units_failed: 0,
      files_eliminated: 0,
      backlog_files_before: 0,
      backlog_files_after: 0,
      bytes_reclaimed: 0,
      stop_reason: "Stalled",
      dry_run: false
    };
    mount(stats({ runs: [run, { ...run, tenant_id: "acme", stop_reason: "Drained" }] }));
    const rows = screen.getAllByTestId("admin-airhouse-stats-run");
    expect(rows[0].textContent).toContain("8 min 16 s");
    expect(rows[0].querySelector(".text-status-error")?.textContent).toBe("Stalled");
    // Nothing to merge and nothing merged is a quiet run, not a failed one.
    expect(rows[1].querySelector(".text-status-error")).toBeNull();
  });
});
