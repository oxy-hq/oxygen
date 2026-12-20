import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { useEffect, useMemo, useRef } from "react";
import { Link } from "react-router-dom";
import { Input } from "@/components/ui/shadcn/input";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useAirhouseFleet } from "@/hooks/api/airhouse/useAdminAirhouse";
import ROUTES from "@/libs/utils/routes";
import { AdminAsync } from "../components/AdminAsync";
import { AdminPageBar } from "../components/AdminPageBar";
import { fleetSummary } from "./airhouseBrowserModel";
import { AirhouseBrowser } from "./components/AirhouseBrowser";
import { DeletionBacklog } from "./components/DeletionBacklog";
import { useAirhouseSelection } from "./useAirhouseSelection";

/**
 * The Airhouse fleet: which workspaces have a warehouse, and is anything wrong — as a
 * column browser (`components/AirhouseBrowser`), the shape `/admin/apps` and
 * `/admin/oltp` have. The severity-sorted triage table is its `All warehouses` pane.
 *
 * **The frame is the custom-app console's, not `AdminPage`'s.** A browser owns the
 * viewport: its tiers scroll on their own and the path bar sits on the bottom edge, which
 * a padded, page-scrolling frame cannot hold. So the page is a full-height column with a
 * one-line bar; the heading is the top bar's breadcrumb.
 *
 * Selection and filter live in the URL (`?org=`, `?ws=`, `?q=`), so any warehouse is a
 * link and Back walks the clicks.
 */
const AdminAirhouse = () => {
  // The whole query: `AdminAsync` needs it to tell a fleet that is still loading from
  // one that failed to load from one that is genuinely empty.
  const fleet = useAirhouseFleet();
  const selection = useAirhouseSelection();
  const summary = useMemo(() => fleetSummary(fleet.data?.rows ?? []), [fleet.data]);
  const searchRef = useRef<HTMLInputElement>(null);

  // `/` focuses the filter, the way every tool an operator already has open does.
  // Ignored while typing, so it still reaches a text field.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "/" || e.metaKey || e.ctrlKey || e.altKey) return;
      const el = e.target as HTMLElement | null;
      if (el && (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.isContentEditable))
        return;
      e.preventDefault();
      searchRef.current?.focus();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  // `FleetTruncation.any()` is a Rust method and does not cross the wire.
  const anyTruncated = Boolean(
    fleet.data?.truncated?.unprovisioned || fleet.data?.truncated?.provisioned
  );

  return (
    <div className='flex h-[calc(100vh-3.5rem)] flex-col' data-testid='admin-airhouse'>
      {/* The surface's one line, absent until there is a fleet to count: "0 of 0
          workspaces provisioned" is a claim, not a placeholder. */}
      <AdminPageBar
        summary={
          <span>
            {fleet.data && (
              <>
                <span data-testid='admin-airhouse-count'>
                  {summary.provisioned} of{" "}
                  {anyTruncated ? `the first ${summary.total}` : summary.total} workspaces
                  provisioned
                </span>
                {" · "}
                <span data-testid='admin-airhouse-summary-attention'>
                  {summary.attention === 0 ? (
                    "all serving"
                  ) : (
                    <span className='text-destructive'>
                      {summary.attention} need{summary.attention === 1 ? "s" : ""} attention
                    </span>
                  )}
                </span>
              </>
            )}
          </span>
        }
        data-testid='admin-airhouse-bar'
      >
        <Link
          to={ROUTES.ADMIN.AIRHOUSE_STATS}
          className='shrink-0 text-muted-foreground text-xs underline-offset-2 hover:text-foreground hover:underline'
          data-testid='admin-airhouse-to-stats'
        >
          Storage and compaction stats
        </Link>
        <div className='relative w-64 shrink-0'>
          <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3 -translate-y-1/2 text-muted-foreground' />
          <Input
            ref={searchRef}
            className='h-7 pl-7 text-xs'
            placeholder='Workspace, org, tenant or bucket…'
            value={selection.query}
            onChange={(e) => selection.setQuery(e.target.value)}
            data-testid='admin-airhouse-filter'
          />
          {!selection.query && (
            <kbd className='pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 border border-border/60 px-1 font-mono text-3xs text-muted-foreground'>
              /
            </kbd>
          )}
        </div>
      </AdminPageBar>

      <AdminAsync
        query={fleet}
        noun='the Airhouse fleet'
        className='p-6'
        // One block, not bars: the first paint is a column rail beside a table, and
        // row bars would mis-promise it.
        skeleton={<Skeleton className='m-6 h-64' />}
      >
        {(loaded) => (
          <>
            <DeletionBacklog fleet={loaded} now={new Date()} />
            <AirhouseBrowser fleet={loaded} summary={summary} selection={selection} />
          </>
        )}
      </AdminAsync>
    </div>
  );
};

export default AdminAirhouse;
