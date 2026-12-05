import { Link } from "react-router-dom";
import ROUTES from "@/libs/utils/routes";
import type { TenantNames } from "@/services/api/airhouseMonitor";
import { tenantName } from "../format";

/**
 * A tenant's name, as a link to its page. A long "org / workspace" is cut with an
 * ellipsis so it cannot push a table's other columns off the page; the title has it whole.
 */
export const TenantLink = ({ tenant }: { tenant: TenantNames }) => {
  const name = tenantName(tenant);
  return (
    <Link
      to={ROUTES.ADMIN.AIRHOUSE_STATS_TENANT(tenant.tenant_id)}
      title={name}
      data-testid={`admin-airhouse-monitor-tenant-link-${tenant.tenant_id}`}
      className='block max-w-40 truncate font-medium underline-offset-2 hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
    >
      {name}
    </Link>
  );
};
