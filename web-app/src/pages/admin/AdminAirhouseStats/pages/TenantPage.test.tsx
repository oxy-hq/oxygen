// @vitest-environment jsdom

import { cleanup, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FLEET_TENANTS, failed, tenant, tenantDetail } from "../monitorFixtures";
import { renderMonitor, serve } from "../monitorTestHarness";

vi.mock("@/services/api/airhouseMonitor");

afterEach(cleanup);

const PATH = "/admin/airhouse/stats/tenants/oxy-ws-pokehouse";

describe("One tenant", () => {
  it("is titled by the workspace, links back to the list and leads with six numbers", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenant-kpis");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("prod");
    const back = screen.getByTestId("admin-airhouse-monitor-tenant-back");
    expect(back.getAttribute("href")).toBe("/admin/airhouse/stats/tenants");
    const value = (id: string) =>
      screen.getByTestId(`admin-airhouse-monitor-tenant-kpis-${id}-value`).textContent;
    expect(value("stored")).toBe("410.0 GiB");
    expect(value("waiting")).toBe("1,204");
    expect(value("queries")).toBe("2,100");
    expect(value("p95")).toBe("1.8 s");
    expect(value("writes")).toBe("31,000");
    expect(screen.getByTestId("admin-airhouse-monitor-tenant-reasons").textContent).toContain(
      "many small files (3 tables)"
    );
  });

  it("falls back to the tenant id for a title when there is no workspace", async () => {
    serve({
      tenant: tenantDetail({
        tenant: tenant({ workspace_name: null, org_name: null, tenant_id: "oxy-ws-initech" })
      })
    });
    renderMonitor("/admin/airhouse/stats/tenants/oxy-ws-initech");
    await screen.findByTestId("admin-airhouse-monitor-tenant-kpis");
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe("oxy-ws-initech");
  });

  it("lists the tables with an upsert tag and their health reasons, clamped but whole", async () => {
    serve();
    renderMonitor(PATH);
    const orders = await screen.findByTestId("admin-airhouse-monitor-table-main.orders");
    expect(orders.textContent).toContain("upsert");
    expect(orders.textContent).toContain("200.0 GiB");
    expect(orders.textContent).toContain("38.1 MiB");
    const reason = within(orders).getByRole("button");
    expect(reason.className).toContain("line-clamp-2");
    expect(reason.textContent).toContain("1,204 files under 8 MiB");
    const events = screen.getByTestId("admin-airhouse-monitor-table-main.events");
    expect(events.textContent).not.toContain("upsert");
  });

  it("shows the three statement lists, without a tenant column", async () => {
    serve();
    renderMonitor(PATH);
    const running = await screen.findByTestId("admin-airhouse-monitor-running");
    expect(running.textContent).toContain("waiting for write lock");
    expect(running.textContent).not.toContain("Tenant");
    expect(screen.getByTestId("admin-airhouse-monitor-slow")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-top")).toBeTruthy();
    expect(screen.getByText("Most total time since pod start")).toBeTruthy();
    expect(screen.getByText("Slowest in the last hour")).toBeTruthy();
  });

  it("shows its maintenance runs and the file sets compaction gave up on", async () => {
    serve();
    renderMonitor(PATH);
    expect(await screen.findAllByTestId("admin-airhouse-monitor-run")).toHaveLength(2);
    expect(screen.getAllByTestId("admin-airhouse-monitor-event")).toHaveLength(1);
  });

  it("leaves the file-set section out when compaction gave up on nothing", async () => {
    serve({ tenant: tenantDetail({ events: [] }) });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenant-kpis");
    expect(screen.queryByTestId("admin-airhouse-monitor-section-events")).toBeNull();
  });

  it("says what was not read, and shows no zeros for it", async () => {
    serve({
      tenant: tenantDetail({
        tenant: {
          ...FLEET_TENANTS[0],
          storage: null,
          compaction: null,
          traffic: null,
          writes_24h: null
        },
        sources: {
          ...tenantDetail().sources,
          fleet: failed("pool timed out"),
          usage: failed("pool timed out"),
          runs: failed("pool timed out"),
          events: failed("pool timed out"),
          pods: failed("no pod answered")
        },
        tables: null,
        runs: null,
        events: null,
        schemas: null,
        running: [],
        slow: [],
        top: []
      })
    });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenant-kpis");
    for (const id of ["stored", "waiting", "queries", "p95", "writes", "lock"]) {
      expect(screen.getByTestId(`admin-airhouse-monitor-tenant-kpis-${id}-value`).textContent).toBe(
        "—"
      );
    }
    expect(screen.getByTestId("admin-airhouse-monitor-tables-not-read").textContent).toBe(
      "Tables not read. pool timed out"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-runs-not-read")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-events-not-read")).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-statements-not-read").textContent).toBe(
      "Statements not read. no pod answered"
    );
    expect(screen.queryByTestId("admin-airhouse-monitor-running-empty")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-runs-empty")).toBeNull();
  });

  it("says a list Airhouse could not read is not read, with its own source's reason", async () => {
    serve({
      tenant: tenantDetail({
        sources: {
          ...tenantDetail().sources,
          usage: failed("catalog scan failed"),
          runs: failed("runs are off"),
          events: failed("events are off")
        },
        schemas: null,
        tables: null,
        runs: null,
        events: null
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-tables-not-read")).textContent).toBe(
      "Tables not read. catalog scan failed"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-runs-not-read").textContent).toBe(
      "Maintenance runs not read. runs are off"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-events-not-read").textContent).toBe(
      "Files compaction gave up on not read. events are off"
    );
    expect(screen.queryByTestId("admin-airhouse-monitor-tables-empty")).toBeNull();
  });

  it("shows the empty text for a list that was read and is empty", async () => {
    serve({ tenant: tenantDetail({ tables: [], schemas: [], runs: [], events: [] }) });
    renderMonitor(PATH);
    expect(await screen.findByTestId("admin-airhouse-monitor-tables-empty")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-monitor-tables-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-runs-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-events-not-read")).toBeNull();
  });

  it("says Airhouse does not list a tenant only when Airhouse said so", async () => {
    serve({ tenant: tenantDetail({ tenant: tenant({ known_to_airhouse: false }) }) });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-tenant-reasons")).textContent).toBe(
      "Oxy has this tenant and Airhouse does not list it."
    );
  });

  it("lists nothing, and calls nothing unread, for a tenant Airhouse does not have", async () => {
    serve({
      tenant: tenantDetail({
        tenant: tenant({ known_to_airhouse: false }),
        tables: null,
        schemas: null,
        runs: null,
        events: null
      })
    });
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tenant-reasons");
    expect(screen.queryByTestId("admin-airhouse-monitor-tables-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-runs-not-read")).toBeNull();
    expect(screen.queryByTestId("admin-airhouse-monitor-events-not-read")).toBeNull();
  });

  it("says the tenant could not be read, not that Airhouse lacks it, when that is unknown", async () => {
    serve({
      tenant: tenantDetail({
        tenant: tenant({ known_to_airhouse: null }),
        sources: { ...tenantDetail().sources, fleet: failed("pool timed out") }
      })
    });
    renderMonitor(PATH);
    const reasons = (await screen.findByTestId("admin-airhouse-monitor-tenant-reasons"))
      .textContent;
    expect(reasons).toContain("could not be read");
    expect(reasons).toContain("pool timed out");
    expect(reasons).not.toContain("does not list it");
  });

  it("shows a table of schemas above the tables when there is more than one", async () => {
    const [main] = tenantDetail().schemas ?? [];
    serve({
      tenant: tenantDetail({
        schemas: [main, { ...main, schema: "staging", tables: 2, bytes: 1024 ** 3 }]
      })
    });
    renderMonitor(PATH);
    const schemas = await screen.findByTestId("admin-airhouse-monitor-schemas");
    const tables = screen.getByTestId("admin-airhouse-monitor-tables");
    expect(schemas.compareDocumentPosition(tables) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(screen.getByTestId("admin-airhouse-monitor-schema-main").textContent).toContain(
      "410.0 GiB"
    );
    expect(screen.getByTestId("admin-airhouse-monitor-schema-staging").textContent).toContain(
      "1.0 GiB"
    );
  });

  it("adds no schema table for a tenant with one schema", async () => {
    serve();
    renderMonitor(PATH);
    await screen.findByTestId("admin-airhouse-monitor-tables");
    expect(screen.queryByTestId("admin-airhouse-monitor-schemas")).toBeNull();
  });

  it("says when the tenant has no history yet, and when history was not read", async () => {
    serve({ tenant: tenantDetail({ history: { interval_secs: 86_400, points: [] } }) });
    renderMonitor(PATH);
    expect(await screen.findByTestId("admin-airhouse-monitor-history-empty")).toBeTruthy();
    cleanup();
    serve({
      tenant: tenantDetail({
        history: null,
        sources: { ...tenantDetail().sources, history: failed("history is off") }
      })
    });
    renderMonitor(PATH);
    expect((await screen.findByTestId("admin-airhouse-monitor-history-not-read")).textContent).toBe(
      "History not read. history is off"
    );
  });

  it("opens from a row of the tenants list", async () => {
    serve();
    renderMonitor("/admin/airhouse/stats/tenants");
    await userEvent.click(
      await screen.findByTestId("admin-airhouse-monitor-tenant-oxy-ws-pokehouse")
    );
    expect(await screen.findByTestId("admin-airhouse-monitor-tenant-page")).toBeTruthy();
    expect(screen.getByTestId("location").textContent).toBe(PATH);
  });

  it("offers a retry when the tenant is unknown", async () => {
    serve({ tenant: new Error("Request failed with status code 404") });
    renderMonitor(PATH);
    expect(await screen.findByTestId("admin-async-error")).toBeTruthy();
  });
});
