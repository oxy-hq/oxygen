import type { TenantStats } from "@/services/api/airhouseStats";
import { tenantReasons } from "../statsModel";
import { TenantFacts } from "./TenantFacts";
import { TenantSchemas } from "./TenantSchemas";

/** What a tenant's row opens to: why it is flagged, its compaction, and who writes to it. */
export const TenantDetail = ({ tenant }: { tenant: TenantStats }) => {
  const reasons = tenantReasons(tenant);
  return (
    <div
      className='space-y-4'
      data-testid={`admin-airhouse-stats-tenant-detail-${tenant.tenant_id}`}
    >
      {reasons.length > 0 ? (
        <ul className='list-disc space-y-0.5 pl-4'>
          {reasons.map((reason) => (
            <li key={reason} className='break-words'>
              {reason}
            </li>
          ))}
        </ul>
      ) : null}
      <TenantFacts tenant={tenant} />
      {tenant.usage ? <TenantSchemas tenantId={tenant.tenant_id} usage={tenant.usage} /> : null}
    </div>
  );
};
