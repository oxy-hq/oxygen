// @vitest-environment jsdom

import { cleanup, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { podBody, pods } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const PATH = "/admin/airhouse/stats/pods";

describe("Data planes", () => {
  it("draws each pod with its four meters, its numbers and its last hour", async () => {
    serve();
    renderMonitor(PATH);
    const pod = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    expect(pod.textContent).toContain("airhouse-dp-0");
    expect(pod.textContent).toContain("0.1.58");
    expect(pod.textContent).toContain("up 1 d 8 h");
    const meter = (id: string) =>
      within(pod).getByTestId(`admin-airhouse-monitor-meter-${id}`).textContent;
    expect(meter("connections")).toBe("Connections14 / 200");
    expect(meter("queries")).toBe("Queries3 / 48");
    expect(meter("threads")).toBe("Execution threads4 / 16");
    expect(meter("warm")).toBe("Warm tenants3 / 8");
    expect(pod.textContent).toContain("64%");
    expect(within(pod).getByTestId("admin-airhouse-monitor-chart-pod-10.0.0.1:8080")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-pods-scale").textContent).toContain("20");
  });

  // The page's sidebars leave a card far narrower than the window, so a window
  // breakpoint put the chart over the meters at 64rem. The card measures itself.
  it("puts the chart beside the meters by the card's own width, not the window's", async () => {
    serve();
    renderMonitor(PATH);
    const pod = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    expect(pod.className.split(" ")).toContain("@container");
    const columns = within(pod)
      .getByTestId("admin-airhouse-monitor-pod-body-10.0.0.1:8080")
      .className.split(" ")
      .filter((name) => name.includes("grid-cols-"));
    expect(columns).toHaveLength(1);
    expect(columns[0].startsWith("@3xl:")).toBe(true);
  });

  it("takes the warning tone on a meter from 90 percent", async () => {
    serve();
    renderMonitor(PATH);
    const busy = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.2:8080");
    const bar = within(
      within(busy).getByTestId("admin-airhouse-monitor-meter-connections")
    ).getByRole("meter");
    expect(bar.firstElementChild?.className).toContain("bg-dot-warning");
    const calm = screen.getByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    const calmBar = within(
      within(calm).getByTestId("admin-airhouse-monitor-meter-connections")
    ).getByRole("meter");
    expect(calmBar.firstElementChild?.className).toContain("bg-foreground");
  });

  it("shows a meter with no limit as its figure alone", async () => {
    const body = podBody();
    const data = pods();
    data.pools[0].pods[0].pod = { ...body, connections: { ...body.connections, max: null } };
    serve({ pods: data });
    renderMonitor(PATH);
    const pod = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    const row = within(pod).getByTestId("admin-airhouse-monitor-meter-connections");
    expect(row.textContent).toBe("Connections14");
    expect(within(row).queryByRole("meter")).toBeNull();
  });

  it("marks a pod whose circuit breaker is open", async () => {
    const body = podBody();
    const data = pods();
    data.pools[0].pods[0].pod = {
      ...body,
      process: { ...body.process, circuit_breaker: { state: "half_open", trips: 2 } }
    };
    serve({ pods: data });
    renderMonitor(PATH);
    const pod = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    expect(pod.textContent).toContain("circuit breaker half open");
    expect(
      within(screen.getByTestId("admin-airhouse-monitor-pod-10.0.0.2:8080")).queryByText(
        /circuit breaker/
      )
    ).toBeNull();
  });

  it("gives a pod that did not answer one row with its error", async () => {
    serve();
    renderMonitor(PATH);
    const down = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.1.1:8080");
    expect(down.textContent).toContain("10.0.1.1:8080");
    expect(down.textContent).toContain("no answer");
    expect(down.textContent).toContain("no answer from Airhouse");
    expect(within(down).queryByRole("meter")).toBeNull();
  });

  it("says an older pod has no monitoring API, without calling it down", async () => {
    const data = pods();
    data.pools[1].pods[0] = {
      address: "10.0.1.1:8080",
      error: "older Airhouse, no monitoring API",
      pod: null
    };
    serve({ pods: data });
    renderMonitor(PATH);
    const old = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.1.1:8080");
    expect(old.textContent).toContain("older Airhouse, no monitoring API");
    expect(old.textContent).not.toContain("no answer");
  });

  it("says a pool that could not be listed", async () => {
    const data = pods();
    data.pools[1] = { ...data.pools[1], error: "no such host", pods: [] };
    serve({ pods: data });
    renderMonitor(PATH);
    const row = await screen.findByTestId("admin-airhouse-monitor-pod-pool-analytics-error");
    expect(row.textContent).toContain("no such host");
  });

  it("keeps every pod row and its error when the pods source is not ok", async () => {
    serve({
      pods: pods({
        sources: { pods: { state: "unavailable", reason: "2 of 3 pods did not answer" } }
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-pods-not-read")).textContent).toBe(
      "Data planes not read. 2 of 3 pods did not answer"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-pod-10.0.0.2:8080")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-pod-10.0.1.1:8080").textContent).toContain(
      "no answer from Airhouse"
    );
  });

  it("draws writes waited over 60 s as a dash when the pod did not say", async () => {
    const body = podBody();
    const data = pods();
    data.pools[0].pods[0].pod = {
      ...body,
      write_lock: { ...body.write_lock, waits_over_60s: null }
    };
    serve({ pods: data });
    renderMonitor(PATH);
    const pod = await screen.findByTestId("admin-airhouse-monitor-pod-10.0.0.1:8080");
    expect(pod.textContent).toContain("—writes waited over 60 s");
    expect(pod.textContent).not.toContain("0writes waited over 60 s");
  });

  it("says the pods were not read instead of listing none", async () => {
    serve({
      pods: pods({
        sources: {
          pods: { state: "not_configured", reason: "AIRHOUSE_DP_STATS_HOSTS is not set" }
        },
        pools: []
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-pods-not-read")).textContent).toBe(
      "Data planes not read. AIRHOUSE_DP_STATS_HOSTS is not set"
    );
    expect(screen.queryByTestId("admin-airhouse-monitor-pods-scale")).toBeNull();
  });
});
