import { ArrowsClockwiseIcon, WarehouseIcon } from "@phosphor-icons/react";
import { useIsFetching, useQueryClient } from "@tanstack/react-query";
import { Link, Navigate, Outlet, Route, Routes, useLocation } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import { useMonitorOverview } from "@/hooks/api/airhouse/useAirhouseMonitor";
import queryKeys from "@/hooks/api/queryKey";
import ROUTES from "@/libs/utils/routes";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminPage } from "../components/AdminPage";
import { MonitorNav } from "./components/MonitorNav";
import { readAt } from "./format";
import { LegacyAirhouseStats } from "./legacy";
import { navCounts } from "./monitorModel";
import { isOverviewPath, monitorPageAt } from "./monitorPages";
import { ActivityPage } from "./pages/ActivityPage";
import { MaintenancePage } from "./pages/MaintenancePage";
import { OverviewPage } from "./pages/OverviewPage";
import { PodsPage } from "./pages/PodsPage";
import { TenantPage } from "./pages/TenantPage";
import { TenantsPage } from "./pages/TenantsPage";

const LEGACY_NOTICE = "This Airhouse predates the monitoring API. Showing the earlier report.";

/**
 * The frame of every console page: the nav beside the page, and the page header.
 *
 * It reads the overview, which the Overview page reads too (one request, shared through
 * the query cache), for the header line, the counts in the nav and the choice of page:
 * an Airhouse that predates the monitoring API gets the earlier report at the console's
 * address and nothing at the others. The nav never waits for it, so Activity can be
 * opened while the control plane is slow; each page in `pages/` states its own loading,
 * failure and empty through `AdminAsync`.
 */
const MonitorFrame = () => {
  const overview = useMonitorOverview();
  const { pathname } = useLocation();
  const queryClient = useQueryClient();
  const fetching = useIsFetching({ queryKey: queryKeys.airhouse.adminMonitorAll() }) > 0;
  const data = overview.data;

  if (data?.api === "legacy") {
    return isOverviewPath(pathname) ? (
      <LegacyAirhouseStats
        notice={
          <p className='text-muted-foreground text-xs' data-testid='admin-airhouse-monitor-legacy'>
            {LEGACY_NOTICE}
          </p>
        }
      />
    ) : (
      <Navigate to={ROUTES.ADMIN.AIRHOUSE_STATS} replace />
    );
  }

  return (
    <AdminPage
      data-testid='admin-airhouse-monitor'
      description={
        data?.configured
          ? `Airhouse ${data.version ?? "(version not read)"}, read at ${readAt(data.generated_at)}.`
          : undefined
      }
      info={
        <>
          Read live from Airhouse on each load and refreshed while the page is open. Nothing is
          stored here except what Airhouse keeps itself: its hourly snapshots feed the 30-day
          charts. A dash means the number was not read, not that it is zero. Alerts are in Grafana.
        </>
      }
      actions={
        <>
          <Button asChild variant='outline' size='sm'>
            <Link to={ROUTES.ADMIN.AIRHOUSE} data-testid='admin-airhouse-monitor-to-warehouses'>
              <WarehouseIcon className='size-4' />
              Warehouses
            </Link>
          </Button>
          <Button
            variant='outline'
            size='sm'
            disabled={fetching}
            onClick={() =>
              queryClient.invalidateQueries({ queryKey: queryKeys.airhouse.adminMonitorAll() })
            }
            data-testid='admin-airhouse-monitor-refresh'
          >
            <ArrowsClockwiseIcon className={`size-4 ${fetching ? "animate-spin" : ""}`} />
            Refresh
          </Button>
        </>
      }
    >
      {data && !data.configured ? (
        <AdminEmptyState
          icon={WarehouseIcon}
          title='Airhouse is not configured on this deployment.'
          data-testid='admin-airhouse-monitor-not-configured'
        />
      ) : (
        <div className='flex flex-col gap-4 lg:flex-row lg:gap-6'>
          <MonitorNav page={monitorPageAt(pathname)} counts={navCounts(data?.findings ?? [])} />
          <div className='min-w-0 flex-1 space-y-5'>
            <Outlet />
          </div>
        </div>
      )}
    </AdminPage>
  );
};

/**
 * Airhouse monitoring: a small console of pages, each at its own address under
 * `/admin/airhouse/stats`, for an operator asking "does anything need me?", then
 * "which tenant?", then "what is running and who is blocked?".
 *
 * Mounted at `admin/airhouse/stats/*`, so the pages are routed here. An Airhouse that
 * predates the monitoring API gets the earlier report instead (see `MonitorFrame`).
 */
export default function AdminAirhouseStats() {
  return (
    <Routes>
      <Route element={<MonitorFrame />}>
        <Route index element={<OverviewPage />} />
        <Route path='tenants' element={<TenantsPage />} />
        <Route path='activity' element={<ActivityPage />} />
        <Route path='pods' element={<PodsPage />} />
        <Route path='maintenance' element={<MaintenancePage />} />
      </Route>
      <Route path='tenants/:tenantId' element={<TenantPage />} />
      <Route path='*' element={<Navigate to={ROUTES.ADMIN.AIRHOUSE_STATS} replace />} />
    </Routes>
  );
}
