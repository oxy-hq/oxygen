import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useMemo } from "react";
import { Input } from "@/components/ui/shadcn/input";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useOltpTenants } from "@/hooks/api/oltp/useAdminOltp";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { formatCount } from "@/pages/admin/utils";
import { AdminAsync } from "../components/AdminAsync";
import { AdminPageBar } from "../components/AdminPageBar";
import { OltpBrowser } from "./components/OltpBrowser";
import { fleetSummary } from "./oltpBrowserModel";
import { useOltpSelection } from "./useOltpSelection";

/**
 * The OLTP fleet: who has a database, what is inside it, and who still needs one — as a
 * column browser (`components/OltpBrowser`), the shape `/admin/apps` has.
 *
 * **The frame is the custom-app console's, not `AdminPage`'s.** A browser owns the
 * viewport: its tiers scroll on their own and the path bar sits on the bottom edge, which
 * a padded, page-scrolling frame cannot hold. So the page is a full-height column with a
 * one-line bar, exactly as `/admin/apps` is; the heading is the top bar's breadcrumb.
 *
 * Selection and filter live in the URL (`?org=`, `?schema=`, `?q=`), so any tenant or
 * schema is a link and Back walks the clicks.
 */
const AdminOltp = () => {
  // The whole query: a fleet that failed to load and a deployment with no tenants are
  // different answers, and only `AdminAsync` keeps them apart.
  const tenants = useOltpTenants();
  const selection = useOltpSelection();
  const summary = useMemo(() => fleetSummary(tenants.data?.rows ?? []), [tenants.data]);
  const fleet = tenants.data;

  return (
    <div className='flex h-[calc(100vh-3.5rem)] flex-col' data-testid='admin-oltp'>
      {/* The surface's one line. Only once there is a fleet to summarise — "0 of 0
          provisioned · all healthy" is a false all-clear, not a placeholder. */}
      <AdminPageBar
        summary={
          <span data-testid='admin-oltp-summary'>
            {tenants.data && (
              <>
                {summary.provisioned} of {fleet?.total_orgs ?? summary.total} organizations
                provisioned · {summary.schemaCount} schema{summary.schemaCount === 1 ? "" : "s"} ·{" "}
                {summary.attention === 0 ? (
                  "all serving"
                ) : (
                  <span className='text-destructive'>
                    {summary.attention} need{summary.attention === 1 ? "s" : ""} attention
                  </span>
                )}
                {/* The server caps the fleet at 500 rows (every provisioned org first), and
                      the filter box is client-side, so a cut org is unreachable from here. */}
                {fleet?.truncated && (
                  <span className={ADMIN_TONE.warn.text} data-testid='admin-oltp-truncated'>
                    {" "}
                    · showing {formatCount(fleet.rows.length)} of {formatCount(fleet.total_orgs)}
                  </span>
                )}
              </>
            )}
          </span>
        }
        data-testid='admin-oltp-bar'
      >
        <div className='relative w-64 shrink-0'>
          <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground' />
          <Input
            className='h-7 pl-7 text-xs'
            placeholder='Org, database, provider or schema…'
            value={selection.query}
            onChange={(e) => selection.setQuery(e.target.value)}
            data-testid='admin-oltp-filter'
          />
        </div>
      </AdminPageBar>

      <AdminAsync
        query={tenants}
        noun='the OLTP fleet'
        className='p-6'
        skeleton={<Skeleton className='m-6 h-64' />}
      >
        {(data) => <OltpBrowser rows={data.rows} summary={summary} selection={selection} />}
      </AdminAsync>
    </div>
  );
};

export default AdminOltp;
