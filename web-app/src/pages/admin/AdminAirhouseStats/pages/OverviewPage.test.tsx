// @vitest-environment jsdom

import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FINDINGS, failed, finding, ok, overview } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const kpi = (id: string) => screen.getByTestId(`admin-airhouse-monitor-kpis-${id}-value`);

describe("Overview", () => {
  it("leads with what needs attention, then the numbers, then the charts", async () => {
    serve();
    renderMonitor();
    const attention = await screen.findByTestId("admin-airhouse-monitor-attention");
    const kpis = screen.getByTestId("admin-airhouse-monitor-kpis");
    const lastHour = screen.getByTestId("admin-airhouse-monitor-section-last-hour");
    expect(attention.compareDocumentPosition(kpis) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(kpis.compareDocumentPosition(lastHour) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("Airhouse stats");
    expect(screen.getByText("Airhouse 0.1.58, read at 18:00:00 UTC.")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-chart-queries")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-chart-stored")).toBeTruthy();
  });

  it("prints each number with its unit and a one-line caption", async () => {
    serve();
    renderMonitor();
    await screen.findByTestId("admin-airhouse-monitor-kpis");
    expect(kpi("queries").textContent).toBe("12.4 /min");
    expect(kpi("failed").textContent).toBe("0.2%");
    expect(kpi("p95").textContent).toBe("250 ms");
    expect(kpi("connections").textContent).toBe("42 / 400");
    expect(kpi("stored").textContent).toBe("742.0 GiB");
    expect(kpi("compaction").textContent).toBe("1 stalled");
    expect(screen.getByTestId("admin-airhouse-monitor-kpis-stored").textContent).toContain(
      "+37.7 GiB in 29 days"
    );
  });

  it("links each finding to its target, and counts them in the nav", async () => {
    serve();
    renderMonitor();
    await screen.findByTestId("admin-airhouse-monitor-attention");
    const link = (kind: string) =>
      screen.getByTestId(`admin-airhouse-monitor-finding-${kind}`).getAttribute("href");
    expect(link("compaction_stalled")).toBe("/admin/airhouse/stats/tenants/oxy-ws-pokehouse");
    expect(link("write_lock_held")).toBe("/admin/airhouse/stats/activity");
    expect(link("connections_near_limit")).toBe("/admin/airhouse/stats/pods");
    expect(screen.getByTestId("admin-airhouse-monitor-nav-tenants-count").textContent).toBe("1");
    expect(screen.getByTestId("admin-airhouse-monitor-nav-pods-count").textContent).toBe("1");
    expect(screen.queryByTestId("admin-airhouse-monitor-nav-maintenance-count")).toBeNull();
  });

  it("lists ten findings and says how many more there are", async () => {
    const many = Array.from({ length: 13 }, (_, i) =>
      finding({ kind: "tier_critical", title: `T${i}` })
    );
    serve({ overview: overview({ findings: many }) });
    renderMonitor();
    const list = await screen.findByTestId("admin-airhouse-monitor-attention");
    expect(within(list).getAllByRole("link")).toHaveLength(10);
    expect(screen.getByTestId("admin-airhouse-monitor-attention-more").textContent).toBe(
      "and 3 more"
    );
  });

  it("says so once when there is nothing to attend to", async () => {
    serve({ overview: overview({ findings: [] }) });
    renderMonitor();
    expect((await screen.findByTestId("admin-airhouse-monitor-attention-empty")).textContent).toBe(
      "Nothing needs attention."
    );
    expect(screen.queryByTestId("admin-airhouse-monitor-nav-tenants-count")).toBeNull();
  });

  it("draws a dash, not zero, for a number that was not measured", async () => {
    const base = overview();
    serve({
      overview: overview({
        findings: [],
        traffic: base.traffic && { ...base.traffic, failed_ratio: null, queries_per_min: 0 },
        fleet: { ...base.fleet, stalled_tenants: null }
      })
    });
    renderMonitor();
    await screen.findByTestId("admin-airhouse-monitor-kpis");
    expect(kpi("failed").textContent).toBe("—");
    expect(kpi("compaction").textContent).toBe("—");
    // Measured zero is a number, quieted.
    expect(kpi("queries").textContent).toBe("0.0 /min");
  });

  it("warns from 2 percent failed and goes to danger from 10", async () => {
    const base = overview();
    const at = (failed_ratio: number) =>
      overview({ traffic: base.traffic && { ...base.traffic, failed_ratio } });
    serve({ overview: at(0.03) });
    renderMonitor();
    await screen.findByTestId("admin-airhouse-monitor-kpis");
    expect(kpi("failed").className).toContain("text-status-warning");
    cleanup();
    serve({ overview: at(0.12) });
    renderMonitor();
    await screen.findByTestId("admin-airhouse-monitor-kpis");
    expect(kpi("failed").className).toContain("text-status-error");
  });

  it("says the pods were not read instead of drawing empty charts", async () => {
    serve({
      overview: overview({
        traffic: null,
        series: null,
        sources: { fleet: ok, pods: failed("no pod answered"), history: ok }
      })
    });
    renderMonitor();
    const notRead = await screen.findByTestId("admin-airhouse-monitor-last-hour-not-read");
    expect(notRead.textContent).toBe("Last hour not read. no pod answered");
    expect(screen.queryByTestId("admin-airhouse-monitor-chart-queries")).toBeNull();
    expect(kpi("queries").textContent).toBe("—");
    expect(kpi("p95").textContent).toBe("—");
    expect(kpi("connections").textContent).toBe("—");
  });

  it("explains an empty history, and a history that was not read", async () => {
    serve({ overview: overview({ history: { interval_secs: 86_400, points: [] } }) });
    renderMonitor();
    expect((await screen.findByTestId("admin-airhouse-monitor-history-empty")).textContent).toBe(
      "History starts once Airhouse records its first hourly snapshot."
    );
    expect(kpi("stored").parentElement?.textContent).not.toContain("days");
    cleanup();
    serve({
      overview: overview({
        history: null,
        sources: { fleet: ok, pods: ok, history: { state: "unsupported", reason: null } }
      })
    });
    renderMonitor();
    expect(
      (await screen.findByTestId("admin-airhouse-monitor-last-30-days-not-read")).textContent
    ).toContain("History not read. This Airhouse predates the monitoring API.");
    expect(screen.queryByTestId("admin-airhouse-monitor-history-empty")).toBeNull();
  });

  it("names the page by the rail and offers a retry when the overview fails", async () => {
    serve({ overview: new Error("boom") });
    renderMonitor();
    expect(await screen.findByTestId("admin-async-error")).toBeTruthy();
    // The nav does not wait for, or depend on, the overview.
    await userEvent.click(screen.getByTestId("admin-airhouse-monitor-nav-pods"));
    expect(screen.getByTestId("location").textContent).toBe("/admin/airhouse/stats/pods");
  });

  it("does not list a finding twice when two share a title", async () => {
    serve({ overview: overview({ findings: FINDINGS }) });
    renderMonitor();
    const list = await screen.findByTestId("admin-airhouse-monitor-attention");
    expect(within(list).getAllByRole("link")).toHaveLength(3);
  });
});
