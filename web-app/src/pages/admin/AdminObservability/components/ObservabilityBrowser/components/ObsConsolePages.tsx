import { GaugeIcon } from "@phosphor-icons/react";
import { useOrgApps } from "@/hooks/api/adminObservability/useOrgApps";
import { useOrgCost } from "@/hooks/api/adminObservability/useOrgCost";
import { useOrgResources } from "@/hooks/api/adminObservability/useOrgResources";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import type { Fleet } from "@/services/api/adminObservability";
import { ComputePanel } from "../../ComputePanel";
import { CostPanel } from "../../CostPanel";
import { OrgStanding } from "../../OrgStanding";
import { PerformancePanel } from "../../PerformancePanel";
import { ResourcesPanel } from "../../ResourcesPanel";

/**
 * The org console, one page per question. Each page is its own component so it calls only
 * the hooks its panels read: walking the Organizations tier on Apps runs the app read per
 * org and nothing else, where the one-scroll console ran all four.
 *
 * Every read keeps its own `AdminAsync`, as before: they come from different stores (cost
 * from Postgres, apps from the observability store), and one being down must not blank
 * the other half.
 */

/** Cost: where this org stands in the fleet, then its LLM spend and what explains it. */
export const ObsCostPage = ({
  orgId,
  days,
  fleet
}: {
  orgId: string;
  days: number;
  /** The rail's fleet read, when it answered: the org's place in the ranking. */
  fleet: Fleet | undefined;
}) => {
  const cost = useOrgCost(orgId, days);
  return (
    <>
      {fleet ? <OrgStanding orgId={orgId} fleet={fleet} /> : null}
      <AdminAsync query={cost} noun="this organization's spend" rows={4}>
        {(data) => <CostPanel cost={data} />}
      </AdminAsync>
    </>
  );
};

/** Resources: metered storage, egress and compute, and the compute composition. */
export const ObsResourcesPage = ({ orgId, days }: { orgId: string; days: number }) => {
  const resources = useOrgResources(orgId, days);
  const apps = useOrgApps(orgId, days);
  return (
    <>
      <AdminAsync query={resources} noun="this organization's resource use" rows={4}>
        {(data) => <ResourcesPanel resources={data} />}
      </AdminAsync>
      {/* Compute draws on both reads, so it renders only once both are in. A half-drawn
          composition would be a lie about the split. */}
      {apps.data?.measured ? <ComputePanel apps={apps.data} resources={resources.data} /> : null}
    </>
  );
};

/** Apps: how the org's custom apps performed. */
export const ObsAppsPage = ({
  orgId,
  orgSlug,
  days
}: {
  orgId: string;
  orgSlug: string;
  days: number;
}) => {
  const apps = useOrgApps(orgId, days);
  return (
    <AdminAsync
      query={apps}
      noun="this organization's app performance"
      rows={4}
      isEmpty={(d) => d.measured && d.total.requests === 0}
      empty={
        <AdminEmptyState
          icon={GaugeIcon}
          title='No app traffic in this window.'
          description='Measured, and nobody opened an app — which is different from not being measured at all.'
          data-testid='admin-observability-apps-empty'
        />
      }
    >
      {(data) => <PerformancePanel apps={data} orgSlug={orgSlug} />}
    </AdminAsync>
  );
};
