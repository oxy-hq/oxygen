import type { MonitorTenantDetail } from "@/services/api/airhouseMonitor";
import { AdminKpiStrip } from "../../../components/AdminKpiStrip";
import { tenantKpis, tenantReasonLines } from "../../tenantModel";
import { MonitorSection } from "../MonitorSection";
import { TenantHistory } from "./TenantHistory";
import { TenantEventsSection, TenantRunsSection, TenantTablesSection } from "./TenantLists";
import { TenantStatements } from "./TenantStatements";

/** Everything the page says about one tenant, below its header. */
export const TenantBody = ({ detail }: { detail: MonitorTenantDetail }) => {
  const reasons = tenantReasonLines(detail);
  // Airhouse answered that it has no such tenant: there is nothing to list,
  // and "not read" would be the wrong thing to say about it.
  const inAirhouse = detail.tenant.known_to_airhouse !== false;
  return (
    <>
      <AdminKpiStrip items={tenantKpis(detail)} data-testid='admin-airhouse-monitor-tenant-kpis' />
      {reasons.length > 0 ? (
        <MonitorSection id='reasons' title='Airhouse reports'>
          <ul className='space-y-1 text-xs' data-testid='admin-airhouse-monitor-tenant-reasons'>
            {reasons.map((reason) => (
              <li key={reason} className='break-words'>
                {reason}
              </li>
            ))}
          </ul>
        </MonitorSection>
      ) : null}
      {inAirhouse ? (
        <>
          <TenantHistory detail={detail} />
          <TenantTablesSection detail={detail} />
          <TenantStatements detail={detail} />
          <TenantRunsSection detail={detail} />
          <TenantEventsSection detail={detail} />
        </>
      ) : null}
    </>
  );
};
