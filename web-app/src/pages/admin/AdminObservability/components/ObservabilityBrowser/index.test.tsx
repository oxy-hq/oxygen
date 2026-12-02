// @vitest-environment jsdom
import { QueryClient, QueryClientProvider, type UseQueryResult } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Fleet, FleetRow } from "@/services/api/adminObservability";
import { useObservabilitySelection } from "../../useObservabilitySelection";
import { ObservabilityBrowser } from ".";

// The pages and the overview fetch and draw charts; this test is about which tiers exist,
// what selecting does to the URL, and that a failed fleet read leaves the pane working.
vi.mock("./components/ObsConsolePages", () => ({
  ObsCostPage: ({ orgId }: { orgId: string }) => <div data-testid='page'>cost {orgId}</div>,
  ObsResourcesPage: ({ orgId }: { orgId: string }) => (
    <div data-testid='page'>resources {orgId}</div>
  ),
  ObsAppsPage: ({ orgId }: { orgId: string }) => <div data-testid='page'>apps {orgId}</div>
}));
vi.mock("../FleetOverview", () => ({
  FleetOverview: () => <div data-testid='overview' />
}));
vi.mock("@/hooks/api/adminObservability/useOrgCost", () => ({
  useOrgCost: () => ({ data: undefined })
}));

const row = (id: string, cost: number): FleetRow => ({
  org_id: id,
  org_name: id[0].toUpperCase() + id.slice(1),
  org_slug: id,
  cost_usd: cost,
  run_count: cost > 0 ? 1 : 0,
  unpriced_runs: 0,
  input_tokens: 0,
  output_tokens: 0,
  cost_per_run_usd: null,
  monthly_run_rate_usd: null,
  unattended_run_share: null,
  cache_hit_share: null,
  requests: 0,
  sessions: 0,
  people: 0,
  apps: 0,
  p95_ms: null,
  failure_rate: null,
  function_compute_gbs: null,
  egress_gb: null,
  storage_gib_month: null,
  storage_usd: null,
  egress_usd: 0,
  compute_usd: null,
  cost_to_serve_usd: cost,
  prior_cost_to_serve_usd: null
});

const FLEET: Fleet = {
  window_days: 30,
  apps_measured: true,
  storage_read: true,
  compute_priced: false,
  prior_read: false,
  prior_missing: "retention",
  provisioned_memory_mb: 128,
  rows: [row("cheap", 4), row("idle", 0), row("dear", 900)]
};

const answered = { data: FLEET, isPending: false, isError: false, error: null };
const failed = {
  data: undefined,
  isPending: false,
  isError: true,
  error: new Error("ClickHouse fleet org traffic query failed"),
  refetch: vi.fn()
};

const Harness = ({ fleet }: { fleet: object }) => {
  const selection = useObservabilitySelection();
  const { pathname, search } = useLocation();
  return (
    <>
      <ObservabilityBrowser fleet={fleet as UseQueryResult<Fleet>} selection={selection} />
      <output data-testid='url'>{pathname + search}</output>
    </>
  );
};

const renderAt = (url: string, fleet: object = answered) =>
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter initialEntries={[url]}>
        <Routes>
          {[
            "/admin/observability",
            "/admin/observability/orgs/:orgId",
            "/admin/observability/orgs/:orgId/:consolePage"
          ].map((path) => (
            <Route key={path} path={path} element={<Harness fleet={fleet} />} />
          ))}
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>
  );

const P = "admin-observability-browser";
const column = (id: string) => screen.queryByTestId(`${P}-column-${id}`);
const optionNames = (id: string) =>
  within(column(id) as HTMLElement)
    .getAllByRole("option")
    .map((o) => o.getAttribute("data-row-id"));

describe("ObservabilityBrowser", () => {
  afterEach(cleanup);

  it("opens on the fleet overview, with orgs most expensive first and idle ones last", () => {
    renderAt("/admin/observability");
    expect(screen.getByTestId("overview")).toBeTruthy();
    expect(column("pages")).toBeNull();
    expect(optionNames("orgs")).toEqual(["__all__", "dear", "cheap", "idle"]);
  });

  it("opens a bare org link on its Cost page, with the Pages tier beside it", () => {
    renderAt("/admin/observability/orgs/dear?days=30");
    expect(screen.getByTestId("page").textContent).toBe("cost dear");
    expect(
      within(column("pages") as HTMLElement)
        .getByRole("option", { selected: true })
        .getAttribute("data-row-id")
    ).toBe("cost");
    expect(screen.getByTestId(`${P}-path`).textContent).toBe("All organizationsDearCost");
  });

  it("keeps the page you are on when you pick another org", () => {
    renderAt("/admin/observability/orgs/dear/apps?days=7");
    fireEvent.click(screen.getByTestId(`${P}-row-orgs-cheap`));
    expect(screen.getByTestId("url").textContent).toBe(
      "/admin/observability/orgs/cheap/apps?days=7"
    );
    expect(screen.getByTestId("page").textContent).toBe("apps cheap");
  });

  it("goes back to the fleet from All organizations, keeping the window", () => {
    renderAt("/admin/observability/orgs/dear/resources?days=90");
    fireEvent.click(screen.getByTestId(`${P}-row-orgs-__all__`));
    expect(screen.getByTestId("url").textContent).toBe("/admin/observability?days=90");
  });

  it("says a page the console does not have, rather than showing another", () => {
    renderAt("/admin/observability/orgs/dear/performance");
    expect(screen.queryByTestId("page")).toBeNull();
    expect(screen.getByTestId("admin-observability-missing-page")).toBeTruthy();
  });

  it("says an org the fleet does not have, without redirecting", () => {
    renderAt("/admin/observability/orgs/gone");
    expect(screen.getByTestId("admin-observability-missing-org")).toBeTruthy();
    expect(screen.getByTestId("url").textContent).toBe("/admin/observability/orgs/gone");
  });

  it("keeps the org's page working when the fleet read fails", () => {
    renderAt("/admin/observability/orgs/dear/apps", failed);
    expect(screen.getByTestId(`${P}-column-orgs-state`).textContent).toContain(
      "Couldn’t load organizations."
    );
    expect(screen.getByTestId("page").textContent).toBe("apps dear");
  });
});
