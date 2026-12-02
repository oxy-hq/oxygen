// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OltpTenantRow } from "@/services/api/oltp";
import { fleetSummary } from "../../oltpBrowserModel";
import { useOltpSelection } from "../../useOltpSelection";
import { OltpBrowser } from ".";

// The panes that fetch are not what this test is about: it checks which tiers exist and
// what selecting does to the URL.
vi.mock("@/pages/admin/components/OltpTenantPanel", () => ({
  OltpTenantPanel: ({ orgId }: { orgId: string }) => <div data-testid='panel'>{orgId}</div>
}));
vi.mock("./components/OltpSchemaDetail", () => ({
  OltpSchemaDetail: ({ schema }: { schema: string }) => <div data-testid='schema'>{schema}</div>
}));

const rows: OltpTenantRow[] = [
  {
    org_id: "acme-id",
    org_name: "Acme",
    database: "oxy_org_acme",
    host: "h",
    provider: "neon",
    region: "",
    status: "active",
    schemas: [
      { schema: "app_bookings", kind: "app", analytics_visible: false },
      { schema: "pipeline_toast", kind: "pipeline", analytics_visible: true }
    ],
    analyst_ready: true,
    platform_drift: false
  },
  {
    org_id: "globex-id",
    org_name: "Globex",
    database: "",
    host: "",
    provider: "",
    region: "",
    status: "none",
    schemas: [],
    analyst_ready: false,
    platform_drift: false
  }
];

const Harness = () => {
  const selection = useOltpSelection();
  const { search } = useLocation();
  return (
    <>
      <OltpBrowser rows={rows} summary={fleetSummary(rows)} selection={selection} />
      <output data-testid='search'>{search}</output>
    </>
  );
};

const renderAt = (url: string) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[url]}>
        <Routes>
          <Route path='/admin/oltp' element={<Harness />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>
  );

const column = (id: string) => screen.queryByTestId(`admin-oltp-browser-column-${id}`);

describe("OltpBrowser", () => {
  afterEach(cleanup);

  it("opens on the fleet with only the Organizations tier, grouped by state", () => {
    renderAt("/admin/oltp");
    expect(column("orgs")).not.toBeNull();
    expect(column("schemas")).toBeNull();
    expect(screen.getByTestId("admin-oltp-overview")).toBeTruthy();
    const orgs = within(column("orgs") as HTMLElement);
    expect(orgs.getByText("Provisioned")).toBeTruthy();
    expect(orgs.getByText("No database")).toBeTruthy();
  });

  it("clicking an org opens its schemas and its database panel", () => {
    renderAt("/admin/oltp");
    fireEvent.click(screen.getByTestId("admin-oltp-browser-row-orgs-acme-id"));
    expect(screen.getByTestId("search").textContent).toBe("?org=acme-id");
    expect(column("schemas")).not.toBeNull();
    expect(screen.getByTestId("panel").textContent).toBe("acme-id");
  });

  it("a schema row opens that schema, and ↑ back to Database clears it", () => {
    renderAt("/admin/oltp?org=acme-id");
    fireEvent.click(screen.getByTestId("admin-oltp-browser-row-schemas-pipeline_toast"));
    expect(screen.getByTestId("search").textContent).toBe("?org=acme-id&schema=pipeline_toast");
    expect(screen.getByTestId("schema").textContent).toBe("pipeline_toast");

    fireEvent.keyDown(within(column("schemas") as HTMLElement).getByRole("listbox"), {
      key: "Home"
    });
    expect(screen.getByTestId("search").textContent).toBe("?org=acme-id");
  });

  it("an org with no database has no Schemas tier at all", () => {
    renderAt("/admin/oltp?org=globex-id");
    expect(column("schemas")).toBeNull();
    expect(screen.getByTestId("panel").textContent).toBe("globex-id");
  });

  it("choosing another org drops the schema rather than carrying it over", () => {
    renderAt("/admin/oltp?org=acme-id&schema=app_bookings");
    fireEvent.click(screen.getByTestId("admin-oltp-browser-row-orgs-globex-id"));
    expect(screen.getByTestId("search").textContent).toBe("?org=globex-id");
  });

  it("says a stale org link is stale instead of showing the fleet", () => {
    renderAt("/admin/oltp?org=gone");
    expect(screen.getByTestId("admin-oltp-missing-org")).toBeTruthy();
  });
});
