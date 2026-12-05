import { CubeIcon } from "@phosphor-icons/react";
import { useMonitorTenants } from "@/hooks/api/airhouse/useAirhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminEmptyState } from "../../components/AdminEmptyState";
import { MonitorLoading } from "../components/MonitorLoading";
import { SourceNotRead } from "../components/SourceNotRead";
import { TenantsControls } from "../components/tenants/TenantsControls";
import { TenantsNotes } from "../components/tenants/TenantsNotes";
import { TenantsTable } from "../components/tenants/TenantsTable";
import { filterTenants, sortTenants, tenantColumns } from "../tenantsModel";
import { useTenantsView } from "../useTenantsView";

/** One row per tenant, worst first, each a link to the tenant's page. */
export const TenantsPage = () => {
  const tenants = useMonitorTenants();
  const view = useTenantsView();
  return (
    <AdminAsync
      query={tenants}
      noun='tenants'
      skeleton={<MonitorLoading id='tenants' what='the tenants' rows={6} />}
    >
      {(data) => {
        if (data.sources.fleet.state !== "ok") {
          return <SourceNotRead id='tenants' what='Tenants' source={data.sources.fleet} />;
        }
        const podsRead = data.sources.pods.state === "ok";
        const shown = sortTenants(filterTenants(data.tenants, view.q), view.sort);
        return (
          <div className='space-y-3'>
            <TenantsControls
              q={view.q}
              onQuery={view.setQ}
              shown={shown.length}
              total={data.tenants.length}
            />
            <TenantsNotes data={data} />
            {shown.length === 0 ? (
              <AdminEmptyState
                size='inline'
                icon={CubeIcon}
                title={data.tenants.length === 0 ? "No tenants." : "No tenant matches."}
                data-testid='admin-airhouse-monitor-tenants-empty'
              />
            ) : (
              <TenantsTable
                tenants={shown}
                columns={tenantColumns(podsRead)}
                sort={view.sort}
                onSort={view.toggleSort}
              />
            )}
          </div>
        );
      }}
    </AdminAsync>
  );
};
