import { useAdminOrgsList } from "@/hooks/api/adminTenants/useAdminOrgs";
import { useAdminUsersList, useAdminUsersPage } from "@/hooks/api/adminTenants/useAdminUsers";
import { useAdminWorkspacesList } from "@/hooks/api/adminTenants/useAdminWorkspaces";
import { useAirhouseFleet } from "@/hooks/api/airhouse/useAdminAirhouse";
import { useCompileWorkspaces } from "@/hooks/api/compiles";
import { useFleetHealth } from "@/hooks/api/customApps/useFleetHealth";
import { useQueueStats, useWorkers } from "@/hooks/api/internalJobs";
import { useOltpTenants } from "@/hooks/api/oltp/useAdminOltp";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import { useWorkspaceHealth } from "@/hooks/api/workspaceHealth/useWorkspaceHealth";
import ROUTES from "@/libs/utils/routes";
import { itemReachable, navItemReachable } from "@/pages/admin/AdminLayout/adminNav";
import {
  airhouseReport,
  appsReport,
  compilesReport,
  healthReport,
  jobsReport,
  oltpReport,
  type SourceReport,
  tenantsReport
} from "./findings";

/** One page of compile rows. The all-clear sentence says so when the page comes back full. */
export const COMPILE_PAGE = 200;
/**
 * One page of each tenant directory. The lists carry no total, so a count that fills the
 * page reads "200+" rather than claiming a fleet size this never saw the end of.
 */
export const TENANT_PAGE = 200;

/** A source of the home: whether this grant reaches it, whether it is still loading, its report. */
type Source = { on: boolean; pending: boolean; report: () => SourceReport };

/** `q` when the grant reaches it, else `undefined`, so a report reads only what it may. */
function only<T>(on: boolean, q: T): T | undefined {
  return on ? q : undefined;
}

/**
 * Every source the home reads, each gated on the same standing its nav entry declares.
 *
 * Fetching is gated, not just rendering: `/admin` is the top bar's "Admin" breadcrumb
 * target and every stale bookmark's destination, so an App Operator holding only
 * `manage_apps` used to land here and fire four requests the server answers 403.
 *
 * Polling is off where the hook allows it. The detail pages poll because someone is
 * watching them; a landing page that re-fetches every few seconds costs the fleet more
 * than it tells the person about to click through. `useFleetHealth` keeps its own 60s
 * interval — it takes no pause flag — so one source does still refresh.
 */
export function useHomeReports(): { reports: SourceReport[]; loading: boolean } {
  const { data: user } = useCurrentUser();
  const standing = {
    isOwner: user?.is_owner ?? false,
    capabilities: user?.platform_capabilities ?? []
  };
  const can = (to: string) => navItemReachable(to, standing);
  const gate = {
    health: can(ROUTES.ADMIN.WORKSPACE_HEALTH),
    jobs: can(ROUTES.ADMIN.INTERNAL_JOBS),
    compiles: can(ROUTES.ADMIN.COMPILES),
    apps: can(ROUTES.ADMIN.CUSTOMER_APPS),
    oltp: can(ROUTES.ADMIN.OLTP),
    airhouse: can(ROUTES.ADMIN.AIRHOUSE),
    // The tenants source reads three directories, each behind its own rule: orgs and
    // users the capability their rail entries declare, workspaces the owner-only gate the
    // cross-org workspace list sits behind. A grant reaching none of them has no source.
    orgs: itemReachable({ capability: "manage_org_settings" }, standing),
    users: itemReachable({ capability: "manage_members" }, standing),
    workspaces: standing.isOwner
  };

  const health = useWorkspaceHealth({ enabled: gate.health });
  const stats = useQueueStats({ paused: true, enabled: gate.jobs });
  const workers = useWorkers({ paused: true, enabled: gate.jobs });
  const compiles = useCompileWorkspaces(
    { limit: COMPILE_PAGE },
    { paused: true, enabled: gate.compiles }
  );
  const apps = useFleetHealth(false, { enabled: gate.apps });
  const oltp = useOltpTenants({ enabled: gate.oltp });
  const airhouse = useAirhouseFleet({ enabled: gate.airhouse });
  const orgs = useAdminOrgsList({ page_size: TENANT_PAGE }, { enabled: gate.orgs });
  const users = useAdminUsersList({ page_size: TENANT_PAGE }, { enabled: gate.users });
  // One row of the very list the org-less finding links to, for its exact total.
  const orgless = useAdminUsersPage({ filter: "no-org", page_size: 1 }, { enabled: gate.users });
  const workspaces = useAdminWorkspacesList(
    { page_size: TENANT_PAGE },
    { enabled: gate.workspaces }
  );

  const tenants = {
    orgs: only(gate.orgs, orgs),
    users: only(gate.users, users),
    workspaces: only(gate.workspaces, workspaces)
  };
  const sources: Source[] = [
    { on: gate.health, pending: health.isPending, report: () => healthReport(health) },
    {
      on: gate.jobs,
      pending: stats.isPending || workers.isPending,
      report: () => jobsReport(stats, workers)
    },
    {
      on: gate.compiles,
      pending: compiles.isPending,
      report: () => compilesReport(compiles, COMPILE_PAGE)
    },
    { on: gate.apps, pending: apps.isPending, report: () => appsReport(apps) },
    {
      on: gate.oltp,
      pending: oltp.isPending,
      // The fleet's rows: every provisioned tenant comes first and is never what the
      // server's 500-row cap cuts, and provisioned tenants are all this report reads.
      report: () => oltpReport({ data: oltp.data?.rows, isError: oltp.isError })
    },
    { on: gate.airhouse, pending: airhouse.isPending, report: () => airhouseReport(airhouse) },
    {
      on: gate.orgs || gate.users || gate.workspaces,
      // The org-less total too, so the finding does not flicker from "91+" to "91".
      pending: [...Object.values(tenants), only(gate.users, orgless)].some((q) => q?.isPending),
      report: () =>
        tenantsReport({
          ...tenants,
          orglessTotal: only(gate.users, orgless),
          pageSize: TENANT_PAGE
        })
    }
  ];

  const live = sources.filter((s) => s.on);
  return { reports: live.map((s) => s.report()), loading: live.some((s) => s.pending) };
}
