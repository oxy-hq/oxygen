// @vitest-environment jsdom

import { cleanup, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { failed, maintenance, ok } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const PATH = "/admin/airhouse/stats/maintenance";

describe("Maintenance", () => {
  it("marks a run that merged nothing, and leaves a drained run quiet", async () => {
    serve();
    renderMonitor(PATH);
    const rows = await screen.findAllByTestId("admin-airhouse-monitor-run");
    expect(rows).toHaveLength(2);
    expect(rows[0].textContent).toContain("Poke House / prod");
    expect(rows[0].textContent).toContain("8 min 16 s");
    expect(rows[0].querySelector(".text-status-error")?.textContent).toBe("Stalled");
    expect(rows[1].querySelector(".text-status-error")).toBeNull();
    expect(rows[1].textContent).toContain("2.0 GiB");
    expect(screen.getByTestId("admin-airhouse-monitor-events").textContent).toContain(
      "files larger than the merge limit"
    );
  });

  it("filters both lists to one tenant through the URL", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-runs");
    await userEvent.selectOptions(
      screen.getByTestId("admin-airhouse-monitor-maintenance-tenant"),
      "oxy-ws-acme"
    );
    expect(screen.getByTestId("location").textContent).toBe(`${PATH}?tenant=oxy-ws-acme`);
    expect(screen.getAllByTestId("admin-airhouse-monitor-run")).toHaveLength(1);
    // Acme has no file set it gave up on, so that section goes.
    expect(screen.queryByTestId("admin-airhouse-monitor-events")).toBeNull();
  });

  it("reads the tenant from the URL, as a finding links to it", async () => {
    serve();
    renderMonitor(`${PATH}?tenant=oxy-ws-pokehouse`);
    await screen.findByTestId("admin-airhouse-monitor-runs");
    expect(screen.getAllByTestId("admin-airhouse-monitor-run")).toHaveLength(1);
    expect(screen.getAllByTestId("admin-airhouse-monitor-event")).toHaveLength(1);
  });

  it("says a tenant has no runs rather than showing every run", async () => {
    serve();
    renderMonitor(`${PATH}?tenant=oxy-ws-nobody`);
    expect(await screen.findByTestId("admin-airhouse-monitor-runs-empty")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-run")).toBeNull();
  });

  it("says the runs and events were not read, not that there are none", async () => {
    serve({
      maintenance: maintenance({
        sources: { runs: failed("pool timed out"), events: failed("pool timed out") },
        runs: [],
        events: []
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-runs-not-read")).textContent).toBe(
      "Maintenance runs not read. pool timed out"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-events-not-read")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-runs-empty")).toBeNull();
  });

  it("says no run was recorded when the read answered with none", async () => {
    serve({
      maintenance: maintenance({ sources: { runs: ok, events: ok }, runs: [], events: [] })
    });
    renderMonitor(PATH);
    expect(await screen.findByTestId("admin-airhouse-monitor-runs-empty")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-events")).toBeNull();
  });
});
