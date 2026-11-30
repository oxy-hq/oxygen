import {
  ArrowRightIcon,
  CheckIcon,
  MinusIcon,
  ShieldCheckIcon,
  WarningIcon
} from "@phosphor-icons/react";
import { Link } from "react-router-dom";
import { useAdminOrgsList } from "@/hooks/api/adminTenants/useAdminOrgs";
import { useAdminUsersList } from "@/hooks/api/adminTenants/useAdminUsers";
import { useAdminWorkspacesList } from "@/hooks/api/adminTenants/useAdminWorkspaces";
import { useCompileWorkspaces } from "@/hooks/api/compiles";
import { useFleetHealth } from "@/hooks/api/customApps/useFleetHealth";
import { useQueueStats, useWorkers } from "@/hooks/api/internalJobs";
import useCurrentUser from "@/hooks/api/users/useCurrentUser";
import { useWorkspaceHealth } from "@/hooks/api/workspaceHealth/useWorkspaceHealth";
import { cn } from "@/libs/shadcn/utils";
import ROUTES from "@/libs/utils/routes";
import { itemReachable, navItemReachable } from "@/pages/admin/AdminLayout/adminNav";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminPage } from "@/pages/admin/components/AdminPage";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import {
  appsReport,
  compilesReport,
  healthReport,
  jobsReport,
  rankFindings,
  type SourceReport,
  tenantsReport
} from "./findings";

/**
 * `/admin` — what the operator sees on arrival.
 *
 * It used to redirect to Custom apps, so the console had no answer to the question people
 * actually open it with: *does anything need me right now?* Answering it meant visiting
 * Workspace health, Internal jobs, Compiles, Apps and the tenant directories in turn and
 * holding five partial pictures in your head. This page asks all of them at once and
 * ranks what comes back. (The tenant directories had a page of their own, the Operator
 * overview — a second "does anything need me", reached only from a link here.)
 *
 * Two rules keep it honest:
 *
 * - **Good news is quiet.** A source with nothing wrong collapses to one line. Giving
 *   "all clear" the same weight as an outage is how a status page stops being read.
 * - **Never show a room you cannot enter.** Each source is gated on the same capability
 *   its nav entry declares, so a narrower staff role sees a shorter page rather than a
 *   column of 403s.
 */
/** One page of compile rows. The all-clear sentence says so when the page comes back full. */
const COMPILE_PAGE = 200;
/** One page of each tenant directory — what the operator overview read, at ~100 orgs ample. */
const TENANT_PAGE = 200;

export default function AdminHome() {
  const { data: user } = useCurrentUser();
  const standing = {
    isOwner: user?.is_owner ?? false,
    capabilities: user?.platform_capabilities ?? []
  };
  const can = (to: string) => navItemReachable(to, standing);

  const canHealth = can(ROUTES.ADMIN.WORKSPACE_HEALTH);
  const canJobs = can(ROUTES.ADMIN.INTERNAL_JOBS);
  const canCompiles = can(ROUTES.ADMIN.COMPILES);
  const canApps = can(ROUTES.ADMIN.CUSTOMER_APPS);
  // The tenants source reads three directories, each behind its own rule: orgs and users
  // the capability their rail entries declare, workspaces the owner-only gate the
  // cross-org workspace list sits behind. A grant reaching none of them has no source.
  const canOrgs = itemReachable({ capability: "manage_org_settings" }, standing);
  const canUsers = itemReachable({ capability: "manage_members" }, standing);
  const canWorkspaces = standing.isOwner;
  const canTenants = canOrgs || canUsers || canWorkspaces;

  // Fetching is gated on the same standing that decides whether the section renders, not
  // just the result: `/admin` is the top bar's "Admin" breadcrumb target and every stale bookmark's
  // destination, so an App Operator holding only `manage_apps` used to land here and fire
  // four requests the server answers 403.
  //
  // Polling is off where the hook allows it. The detail pages poll because someone is
  // watching them; a landing page that re-fetches every few seconds costs the fleet more
  // than it tells the person about to click through. `useFleetHealth` keeps its own 60s
  // interval — it takes no pause flag — so one of the four does still refresh.
  const health = useWorkspaceHealth({ enabled: canHealth });
  const stats = useQueueStats({ paused: true, enabled: canJobs });
  const workers = useWorkers({ paused: true, enabled: canJobs });
  const compiles = useCompileWorkspaces(
    { limit: COMPILE_PAGE },
    { paused: true, enabled: canCompiles }
  );
  const apps = useFleetHealth(false, { enabled: canApps });
  const orgs = useAdminOrgsList({ page_size: TENANT_PAGE }, { enabled: canOrgs });
  const users = useAdminUsersList({ page_size: TENANT_PAGE }, { enabled: canUsers });
  const workspaces = useAdminWorkspacesList({ page_size: TENANT_PAGE }, { enabled: canWorkspaces });

  const reports: SourceReport[] = [
    canHealth ? healthReport(health) : null,
    canJobs ? jobsReport(stats, workers) : null,
    canCompiles ? compilesReport(compiles, COMPILE_PAGE) : null,
    canApps ? appsReport(apps) : null,
    canTenants
      ? tenantsReport({
          orgs: canOrgs ? orgs : undefined,
          users: canUsers ? users : undefined,
          workspaces: canWorkspaces ? workspaces : undefined
        })
      : null
  ].filter((r): r is SourceReport => r !== null);

  const findings = rankFindings(reports);
  const clear = reports.filter((r) => r.findings.length === 0);
  const unanswered = clear.filter((r) => r.okTone === "unknown").length;
  const loading =
    (canHealth && health.isPending) ||
    (canJobs && (stats.isPending || workers.isPending)) ||
    (canCompiles && compiles.isPending) ||
    (canApps && apps.isPending) ||
    (canOrgs && orgs.isPending) ||
    (canUsers && users.isPending) ||
    (canWorkspaces && workspaces.isPending);

  return (
    <AdminPage
      description={
        loading
          ? "Checking the fleet…"
          : findings.length > 0
            ? `${findings.length} thing${findings.length === 1 ? "" : "s"} need attention, worst first.`
            : unanswered > 0
              ? // "Nothing needs attention" is a claim, and it needs every source to have
                // answered before it can be made.
                `Nothing needs attention among the sources that answered — ${unanswered} could not be checked.`
              : "Nothing needs attention right now."
      }
      data-testid='admin-home'
    >
      {findings.length > 0 ? (
        <ul className='space-y-2' data-testid='admin-home-findings'>
          {findings.map((f) => {
            const tone = ADMIN_TONE[f.tone];
            return (
              <li key={`${f.source.key}-${f.id}`}>
                <Link
                  to={f.to}
                  data-testid={`admin-home-finding-${f.id}`}
                  className={cn(
                    "group flex items-center gap-3 border p-3 transition-colors",
                    tone.bg,
                    "border-transparent ring-1 ring-inset hover:border-foreground/20",
                    tone.ring
                  )}
                >
                  <span className={cn("size-2 shrink-0 rounded-full", tone.dot)} aria-hidden />
                  <span className='min-w-0 flex-1'>
                    <span className={cn("font-medium text-xs", tone.text)}>{f.title}</span>
                    <span className='ml-2 text-muted-foreground text-xs'>{f.detail}</span>
                    {/* On a phone the page's name goes under the finding: beside it, its
                        column squeezed the finding to three words a line. */}
                    <span className='font-semibold mt-1 block text-xs text-muted-foreground uppercase tracking-eyebrow sm:hidden'>
                      {f.source.label}
                    </span>
                  </span>
                  <span className='font-semibold hidden shrink-0 text-xs text-muted-foreground uppercase tracking-eyebrow sm:inline'>
                    {f.source.label}
                  </span>
                  <ArrowRightIcon className='size-3 shrink-0 text-muted-foreground transition-transform group-hover:translate-x-0.5' />
                </Link>
              </li>
            );
          })}
        </ul>
      ) : null}

      {reports.length === 0 ? (
        // A staff grant that reaches none of the four operational surfaces. Rare, but the
        // alternative is a blank page that looks broken rather than correctly narrow.
        <AdminEmptyState
          icon={ShieldCheckIcon}
          title='Nothing to monitor with this grant.'
          description='Your platform grant does not reach workspace health, internal jobs, compiles, custom apps or the tenant directories. The rail shows everything you can open.'
        />
      ) : null}

      {clear.length > 0 ? (
        <section data-testid='admin-home-clear' className='space-y-1'>
          {findings.length > 0 ? (
            <p className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
              Otherwise clear
            </p>
          ) : null}
          <ul className='divide-y divide-border/60 overflow-hidden border border-border/60'>
            {clear.map((r) => (
              <li key={r.key}>
                <Link
                  to={r.to}
                  data-testid={`admin-home-clear-${r.key}`}
                  className='flex items-center gap-2.5 px-3 py-2 transition-colors hover:bg-muted/40'
                >
                  {r.okTone === "unknown" ? (
                    <WarningIcon
                      className={cn("size-3 shrink-0", ADMIN_TONE.warn.text)}
                      aria-hidden
                    />
                  ) : r.okTone === "muted" ? (
                    <MinusIcon
                      className={cn("size-3 shrink-0", ADMIN_TONE.muted.text)}
                      aria-hidden
                    />
                  ) : (
                    <CheckIcon className={cn("size-3 shrink-0", ADMIN_TONE.ok.text)} aria-hidden />
                  )}
                  <span className='w-40 shrink-0 font-medium text-xs'>{r.label}</span>
                  <span className='min-w-0 flex-1 truncate text-muted-foreground text-xs'>
                    {loading ? "Checking…" : r.ok}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      ) : null}
    </AdminPage>
  );
}
