import { ArrowLeftIcon } from "@phosphor-icons/react";
import { Link, Navigate, useParams } from "react-router-dom";
import { useMonitorOverview, useMonitorTenant } from "@/hooks/api/airhouse/useAirhouseMonitor";
import ROUTES from "@/libs/utils/routes";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminPage } from "../../components/AdminPage";
import { MonitorLoading } from "../components/MonitorLoading";
import { TenantBody } from "../components/tenant/TenantBody";

/**
 * One tenant. It sits outside the console's frame: the title is the tenant's own name,
 * and the way back to the list is a link in the header.
 */
export const TenantPage = () => {
  const { tenantId = "" } = useParams();
  const overview = useMonitorOverview();
  const detail = useMonitorTenant(tenantId);

  if (overview.data?.api === "legacy") {
    return <Navigate to={ROUTES.ADMIN.AIRHOUSE_STATS} replace />;
  }

  const tenant = detail.data?.tenant;
  return (
    <AdminPage
      data-testid='admin-airhouse-monitor-tenant-page'
      title={tenant?.workspace_name ?? tenantId}
      description={
        <span className='flex flex-wrap items-center gap-x-2'>
          <Link
            to={ROUTES.ADMIN.AIRHOUSE_STATS_TENANTS}
            data-testid='admin-airhouse-monitor-tenant-back'
            className='inline-flex items-center gap-1 text-foreground underline-offset-2 hover:underline'
          >
            <ArrowLeftIcon className='size-3' aria-hidden />
            Tenants
          </Link>
          {tenant?.org_name ? <span>{tenant.org_name}</span> : null}
          <span className='font-mono text-subtle-foreground'>{tenantId}</span>
        </span>
      }
    >
      <AdminAsync
        query={detail}
        noun='this tenant'
        skeleton={<MonitorLoading id='tenant' what='this tenant' rows={6} />}
      >
        {(data) => <TenantBody detail={data} />}
      </AdminAsync>
    </AdminPage>
  );
};
