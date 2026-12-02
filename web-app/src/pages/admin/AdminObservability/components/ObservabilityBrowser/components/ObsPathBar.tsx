import { useOrgCost } from "@/hooks/api/adminObservability/useOrgCost";
import { PathBar } from "@/pages/admin/AdminCustomApps/components/AppBrowser/PathBar";
import type { Fleet } from "@/services/api/adminObservability";
import { type ObsPageId, type ObsView, obsPath } from "../../../observabilityBrowserModel";
import { OBS_BROWSER } from "./ObsOrgsColumn";

/**
 * The path bar, naming the org from the fleet read or, when that read did not answer, from
 * the cost read — the same query the pane asks for its heading, so it costs nothing extra.
 * Either way it says an org is selected, so the way back up is never missing.
 */
export const ObsPathBar = ({
  orgId,
  page,
  view,
  fleet
}: {
  orgId: string | null;
  page: ObsPageId | null;
  view: ObsView;
  fleet: Fleet | undefined;
}) => {
  const fleetName = fleet?.rows.find((r) => r.org_id === orgId)?.org_name;
  const identity = useOrgCost(orgId && !fleetName ? orgId : undefined, view.days).data?.org;
  const name = fleetName ?? identity?.name ?? "Organization";
  return (
    <PathBar
      segments={obsPath(orgId ? { id: orgId, name } : null, page, view)}
      testId={`${OBS_BROWSER}-path`}
    />
  );
};
