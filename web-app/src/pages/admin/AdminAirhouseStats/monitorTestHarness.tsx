import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { vi } from "vitest";
import { TooltipProvider } from "@/components/ui/shadcn/tooltip";
import * as api from "@/services/api/airhouseMonitor";
import AdminAirhouseStats from "./index";
import * as fixtures from "./monitorFixtures";

/**
 * Mounts the console at a path with the API client mocked. Each test file calls
 * `vi.mock("@/services/api/airhouseMonitor")` once, then `serve` to say what each
 * endpoint answers. An endpoint left out answers with its fixture; pass an `Error`
 * to make it fail, or a promise to decide in the test when it answers.
 */
type Answer<T> = T | Error | Promise<T>;

export interface Served {
  overview?: Answer<api.MonitorOverview>;
  /** The overview's quick part. Left out, it answers what `overview` answers. */
  overviewPods?: Answer<api.MonitorOverview>;
  tenants?: Answer<api.MonitorTenantsResponse>;
  tenant?: Answer<api.MonitorTenantDetail>;
  activity?: Answer<api.MonitorActivity>;
  pods?: Answer<api.MonitorPods>;
  maintenance?: Answer<api.MonitorMaintenance>;
}

const answer = <T,>(value: Answer<T>) =>
  value instanceof Error ? Promise.reject(value) : Promise.resolve(value);

export function serve(served: Served = {}) {
  vi.mocked(api.getMonitorOverview).mockImplementation((part) =>
    answer(
      (part === "pods" ? served.overviewPods : undefined) ?? served.overview ?? fixtures.overview()
    )
  );
  vi.mocked(api.getMonitorTenants).mockImplementation(() =>
    answer(served.tenants ?? fixtures.tenantsResponse())
  );
  vi.mocked(api.getMonitorTenant).mockImplementation(() =>
    answer(served.tenant ?? fixtures.tenantDetail())
  );
  vi.mocked(api.getMonitorActivity).mockImplementation(() =>
    answer(served.activity ?? fixtures.activity())
  );
  vi.mocked(api.getMonitorPods).mockImplementation(() => answer(served.pods ?? fixtures.pods()));
  vi.mocked(api.getMonitorMaintenance).mockImplementation(() =>
    answer(served.maintenance ?? fixtures.maintenance())
  );
}

const Location = () => {
  const { pathname, search } = useLocation();
  return <output data-testid='location'>{`${pathname}${search}`}</output>;
};

export function renderMonitor(path = "/admin/airhouse/stats") {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <TooltipProvider>
          <Routes>
            <Route path='/admin/airhouse/stats/*' element={<AdminAirhouseStats />} />
          </Routes>
          <Location />
        </TooltipProvider>
      </MemoryRouter>
    </QueryClientProvider>
  );
}
