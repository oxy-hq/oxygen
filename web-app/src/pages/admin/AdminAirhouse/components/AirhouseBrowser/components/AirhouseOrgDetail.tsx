import { ArrowSquareOutIcon } from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import ROUTES from "@/libs/utils/routes";
import { AdminSectionLabel } from "@/pages/admin/components/AdminSectionLabel";
import { type AirhouseOrg, isProvisioned } from "../../../airhouseBrowserModel";
import { bySeverityThenName } from "../../../severity";
import { AirhouseFleetTable } from "../../AirhouseFleetTable";
import { AirhouseUnprovisionedRow } from "../../AirhouseUnprovisionedRow";

/**
 * One org's slice of the fleet: its warehouses in the overview's own triage table, then
 * its workspaces without one, each with Provision.
 *
 * The same table at both levels on purpose, so a row read here means what it means on
 * `All warehouses`, and an org with several workspaces compares them side by side.
 */
export const AirhouseOrgDetail = ({ org, truncated }: { org: AirhouseOrg; truncated: boolean }) => {
  const live = org.workspaces.filter(isProvisioned).sort(bySeverityThenName);
  const empty = org.workspaces.filter((w) => !isProvisioned(w));
  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-airhouse-org-detail'>
      <div className='flex items-center justify-between gap-2'>
        <h2 className='truncate font-semibold text-md'>{org.name}</h2>
        {/* The org page holds everything else about the tenant; this surface stays on
            its warehouses. A link, so it opens beside rather than instead of. */}
        {org.orgId && (
          <Link
            to={ROUTES.ADMIN.ORG_DETAIL(org.orgId)}
            className='inline-flex shrink-0 items-center gap-1 text-muted-foreground text-xs hover:text-foreground hover:underline'
            data-testid='admin-airhouse-org-detail-link'
          >
            Organization
            <ArrowSquareOutIcon className='size-3' aria-hidden />
          </Link>
        )}
      </div>

      {/* An org's list is only as whole as the fleet response it was folded from. */}
      {truncated && (
        <p className='text-warning text-xs' data-testid='admin-airhouse-org-detail-truncated'>
          The fleet list was cut short, so this organization may have more workspaces than shown.
        </p>
      )}

      {live.length > 0 && (
        <div className='flex flex-col gap-2' data-testid='admin-airhouse-org-detail-provisioned'>
          <AdminSectionLabel trailing={String(live.length)}>Warehouses</AdminSectionLabel>
          <AirhouseFleetTable rows={live} />
        </div>
      )}

      {empty.length > 0 && (
        <div className='flex flex-col gap-2' data-testid='admin-airhouse-org-detail-unprovisioned'>
          <AdminSectionLabel trailing={String(empty.length)}>No warehouse</AdminSectionLabel>
          <div className='grid gap-x-6 md:grid-cols-2'>
            {empty.map((w) => (
              <AirhouseUnprovisionedRow key={w.workspace_id} row={w} />
            ))}
          </div>
        </div>
      )}
    </div>
  );
};
