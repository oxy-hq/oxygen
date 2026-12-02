import { ArrowSquareOutIcon, BuildingsIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import ROUTES from "@/libs/utils/routes";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { OltpTenantPanel } from "@/pages/admin/components/OltpTenantPanel";
import type { OltpTenantRow } from "@/services/api/oltp";
import type { SelectHow } from "../../../../AdminCustomApps/components/AppBrowser/useColumnKeys";
import type { FleetSummary } from "../../../oltpBrowserModel";
import { OltpFleetOverview } from "./OltpFleetOverview";
import { OltpSchemaDetail } from "./OltpSchemaDetail";

/**
 * The working surface to the right of the tiers. It adds no new management surface:
 *
 * - nothing selected → the fleet overview (numbers, then every tenant);
 * - an org → `OltpTenantPanel`, the same panel the org page shows, so "manage this
 *   database" still has one implementation and two ways in;
 * - a schema → that writer's own page.
 *
 * A stale `?org=` says it is stale. It never redirects: the columns stay up beside it, so
 * the next org is one keypress away.
 */
export const OltpDetailPane = ({
  rows,
  summary,
  query,
  orgId,
  org,
  schema,
  onSelectOrg
}: {
  rows: readonly OltpTenantRow[];
  summary: FleetSummary;
  query: string;
  orgId: string | null;
  org: OltpTenantRow | null;
  schema: string | null;
  onSelectOrg: (orgId: string, how: SelectHow) => void;
}) => {
  if (orgId && !org) {
    return (
      <AdminEmptyState
        icon={BuildingsIcon}
        title='No organization with that id.'
        description='It may have been deleted, or the link is from another deployment.'
        data-testid='admin-oltp-missing-org'
      />
    );
  }

  if (!org) {
    return (
      <OltpFleetOverview rows={rows} summary={summary} query={query} onSelectOrg={onSelectOrg} />
    );
  }

  if (schema)
    return <OltpSchemaDetail key={`${org.org_id}/${schema}`} orgId={org.org_id} schema={schema} />;

  return (
    <div className='flex min-w-0 flex-col gap-3' data-testid='admin-oltp-detail'>
      <div className='flex items-center justify-between gap-2'>
        <h2 className='truncate font-semibold text-md'>{org.org_name}</h2>
        {/* The org page holds everything else about the tenant; this surface stays on
            its database. A link, so it opens beside rather than instead of. */}
        <Link
          to={ROUTES.ADMIN.ORG_DETAIL(org.org_id)}
          className='inline-flex shrink-0 items-center gap-1 text-muted-foreground text-xs hover:text-foreground hover:underline'
          data-testid='admin-oltp-detail-org-link'
        >
          Organization
          <ArrowSquareOutIcon className='size-3' aria-hidden />
        </Link>
      </div>
      <OltpTenantPanel orgId={org.org_id} />
    </div>
  );
};
