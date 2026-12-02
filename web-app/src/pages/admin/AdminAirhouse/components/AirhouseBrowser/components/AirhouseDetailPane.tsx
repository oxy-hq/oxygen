import { BuildingsIcon, WarehouseIcon } from "@phosphor-icons/react";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { AirhouseFleet, AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import type { AirhouseOrg } from "../../../airhouseBrowserModel";
import { AirhouseFleetOverview } from "./AirhouseFleetOverview";
import { AirhouseOrgDetail } from "./AirhouseOrgDetail";
import { AirhouseWorkspaceDetail } from "./AirhouseWorkspaceDetail";

/**
 * The working surface to the right of the tiers:
 *
 * - nothing selected → the fleet's triage queue (`AirhouseFleetOverview`);
 * - an org → its slice of that queue;
 * - a workspace → its warehouse's facts, or Provision.
 *
 * A stale `?org=` or `?ws=` says it is stale. It never redirects: the columns stay up
 * beside it, so the next org is one keypress away. When the server cut the fleet short,
 * "not found" is not evidence of deletion, so the words say the row may be past the cut.
 */
export const AirhouseDetailPane = ({
  fleet,
  query,
  orgKey,
  org,
  workspaceId,
  workspace
}: {
  fleet: AirhouseFleet;
  query: string;
  orgKey: string | null;
  org: AirhouseOrg | null;
  workspaceId: string | null;
  workspace: AirhouseFleetRow | null;
}) => {
  const truncated = Boolean(fleet.truncated?.provisioned || fleet.truncated?.unprovisioned);
  const gone = truncated
    ? "The fleet list was cut short, so it may exist past the rows the server returned."
    : undefined;
  if (orgKey && !org) {
    return (
      <AdminEmptyState
        icon={BuildingsIcon}
        title='No organization with that id.'
        description={gone ?? "It may have been deleted, or the link is from another deployment."}
        data-testid='admin-airhouse-missing-org'
      />
    );
  }
  if (!org) return <AirhouseFleetOverview fleet={fleet} query={query} />;
  if (workspaceId && !workspace) {
    return (
      <AdminEmptyState
        icon={WarehouseIcon}
        title={`No workspace with that id in ${org.name}.`}
        description={gone ?? "It may have been deleted or moved to another organization."}
        data-testid='admin-airhouse-missing-workspace'
      />
    );
  }
  if (workspace) return <AirhouseWorkspaceDetail key={workspace.workspace_id} row={workspace} />;
  return <AirhouseOrgDetail org={org} truncated={truncated} />;
};
