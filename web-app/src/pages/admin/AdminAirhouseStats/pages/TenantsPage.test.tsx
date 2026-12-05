// @vitest-environment jsdom

import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FLEET_TENANTS, failed, tenantsResponse } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const PATH = "/admin/airhouse/stats/tenants";
const rowIds = () =>
  screen
    .getAllByTestId(/^admin-airhouse-monitor-tenant-oxy-ws-/)
    .map((el) => el.getAttribute("data-testid")?.replace("admin-airhouse-monitor-tenant-", ""));

describe("Tenants", () => {
  it("lists every tenant in the server's order, each a link to its page", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(rowIds()).toEqual(FLEET_TENANTS.map((t) => t.tenant_id));
    const first = screen.getByTestId("admin-airhouse-monitor-tenant-oxy-ws-pokehouse");
    expect(first.getAttribute("href")).toBe("/admin/airhouse/stats/tenants/oxy-ws-pokehouse");
    expect(first.textContent).toContain("prod");
    expect(first.textContent).toContain("Poke House");
    expect(first.textContent).toContain("compaction stalled");
    expect(first.textContent).toContain("lock held 4m");
    expect(first.textContent).toContain("none in 16 runs");
    expect(first.textContent).toContain("1.8 s");
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-count").textContent).toBe(
      "6 tenants"
    );
    expect(
      screen.getByTestId("admin-airhouse-monitor-nav-tenants").getAttribute("aria-current")
    ).toBe("page");
  });

  it("shows the Airhouse id, in mono, for a tenant with no workspace", async () => {
    serve();
    renderMonitor(PATH);
    const row = await screen.findByTestId("admin-airhouse-monitor-tenant-oxy-ws-initech");
    expect(row.querySelector(".font-mono")?.textContent).toBe("oxy-ws-initech");
  });

  it("leaves the traffic columns out, and says why once, when the pods were not read", async () => {
    serve({
      tenants: tenantsResponse({
        sources: { ...tenantsResponse().sources, pods: failed("no pod answered") },
        tenants: FLEET_TENANTS.map((t) => ({ ...t, traffic: null }))
      })
    });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-header-queries")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-header-failed")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-header-p95")).toBeNull();
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-header-stored")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-no-traffic").textContent).toContain(
      "no pod answered"
    );
    // One header row plus six tenants, each with six cells: no traffic dashes.
    const row = screen.getByTestId("admin-airhouse-monitor-tenant-oxy-ws-acme");
    expect(row.children).toHaveLength(6);
  });

  it("explains the dashes: one line for each column source that was not read", async () => {
    serve({
      tenants: tenantsResponse({
        sources: {
          ...tenantsResponse().sources,
          usage: failed("catalog scan failed"),
          health: failed("health is off"),
          runs: failed("runs are off")
        }
      })
    });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-usage-not-read").textContent).toBe(
      "Stored, rows and files not read. catalog scan failed"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-health-not-read").textContent).toBe(
      "Tier and backlog not read. health is off"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-runs-not-read").textContent).toBe(
      "Maintenance columns not read. runs are off"
    );
  });

  it("says nothing extra when every source answered", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-usage-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-health-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-runs-not-read")).toBeNull();
  });

  it("filters through the URL", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    await userEvent.type(screen.getByTestId("admin-airhouse-monitor-tenants-filter"), "glob");
    expect(screen.getByTestId("location").textContent).toBe(`${PATH}?q=glob`);
    expect(rowIds()).toEqual(["oxy-ws-globex"]);
    expect(screen.getByTestId("admin-airhouse-monitor-tenants-count").textContent).toBe(
      "1 of 6 tenants"
    );
  });

  it("starts from a filter in the URL, and says when nothing matches", async () => {
    serve();
    renderMonitor(`${PATH}?q=zzz`);
    expect(await screen.findByTestId("admin-airhouse-monitor-tenants-empty")).toBeTruthy();
    expect(
      (screen.getByTestId("admin-airhouse-monitor-tenants-filter") as HTMLInputElement).value
    ).toBe("zzz");
  });

  it("sorts through the URL, marks the sorted column, and goes back on a second click", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    const header = screen.getByTestId("admin-airhouse-monitor-tenants-header-queries");
    await userEvent.click(within(header).getByRole("button", { name: /^(Queries|Stored)/ }));
    expect(screen.getByTestId("location").textContent).toBe(`${PATH}?sort=queries`);
    expect(rowIds().slice(0, 3)).toEqual(["oxy-ws-pokehouse", "oxy-ws-globex", "oxy-ws-acme"]);
    expect(
      within(header)
        .getByRole("button", { name: /^(Queries|Stored)/ })
        .getAttribute("aria-pressed")
    ).toBe("true");
    await userEvent.click(within(header).getByRole("button", { name: /^(Queries|Stored)/ }));
    expect(screen.getByTestId("location").textContent).toBe(PATH);
    expect(rowIds()).toEqual(FLEET_TENANTS.map((t) => t.tenant_id));
  });

  it("reads the sort from the URL", async () => {
    serve();
    renderMonitor(`${PATH}?sort=stored`);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(
      within(screen.getByTestId("admin-airhouse-monitor-tenants-header-stored"))
        .getByRole("button", { name: /^(Queries|Stored)/ })
        .getAttribute("aria-pressed")
    ).toBe("true");
  });

  it("says so when the server cut the list, and not otherwise", async () => {
    serve({ tenants: tenantsResponse({ total: 1_234, truncated: true }) });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-tenants-cut")).textContent).toBe(
      "The first 6 of 1,234 tenants, worst first. The filter and the sort reach only these."
    );
    cleanup();
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-cut")).toBeNull();
  });

  it("says how old the scan is when Airhouse answered with an earlier one", async () => {
    const aged = (age_secs: number) =>
      tenantsResponse({
        sources: { ...tenantsResponse().sources, health: { state: "ok", reason: null, age_secs } }
      });
    serve({ tenants: aged(3 * 3600 + 60) });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-tenants-old-scan")).textContent).toBe(
      "Tier and backlog are from a scan 3 h ago. The page shows the next scan when Airhouse finishes it."
    );
    cleanup();
    serve({ tenants: aged(120) });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenants-table");
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-old-scan")).toBeNull();
  });

  it("says the tenants were not read instead of listing none", async () => {
    serve({
      tenants: tenantsResponse({
        sources: { ...tenantsResponse().sources, fleet: failed("pool timed out") },
        tenants: []
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-tenants-not-read")).textContent).toBe(
      "Tenants not read. pool timed out"
    );
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-empty")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-tenants-table")).toBeNull();
  });
});
