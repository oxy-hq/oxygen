import { CalendarDotsIcon, MagnifyingGlassIcon } from "@phosphor-icons/react";
import { Link, useMatch } from "react-router-dom";
import { Button } from "@/components/ui/shadcn/button";
import { Input } from "@/components/ui/shadcn/input";
import { useObservabilityFleet } from "@/hooks/api/adminObservability/useObservabilityFleet";
import ROUTES from "@/libs/utils/routes";
import { AdminPageBar } from "../components/AdminPageBar";
import { ObservabilityBrowser } from "./components/ObservabilityBrowser";
import { WindowPicker } from "./components/WindowPicker";
import { useObservabilitySelection } from "./useObservabilitySelection";
import { WeeklyUsage } from "./weekly/WeeklyUsage";

/**
 * Admin → Observability: what an org costs us, and how its apps perform — as a column
 * browser (`components/ObservabilityBrowser`), the shape `/admin/apps` has.
 *
 * **The frame is the custom-app console's, not `AdminPage`'s.** A browser owns the
 * viewport: its tiers scroll on their own and the path bar sits on the bottom edge, which
 * a padded, page-scrolling frame cannot hold. So the page is a full-height column with a
 * one-line bar; the heading is the top bar's breadcrumb.
 *
 * Everything an operator is looking at lives in the URL — the org and page in the path,
 * the window (`?days=`) and filter (`?q=`) in the query — so a pasted link shows it.
 */
const AdminObservability = () => {
  // Last week's usage report: a view of this surface, routed (`/weekly`) rather than a
  // tier. It has its own fixed period — the report's week — so the window does not apply.
  const weekly = useMatch(ROUTES.ADMIN.OBSERVABILITY_WEEKLY);
  const selection = useObservabilitySelection();
  // The rail's read: every org with its cost to serve, in the window. A direct link to one
  // org runs it too, since the Organizations tier is made of it; it is the same read the
  // list page has always run, and the org's rank on its Cost page comes from it.
  const fleet = useObservabilityFleet(selection.days, { enabled: !weekly });
  if (weekly) return <WeeklyUsage />;

  return (
    <div className='flex h-[calc(100vh-3.5rem)] flex-col' data-testid='admin-observability'>
      <AdminPageBar data-testid='admin-observability-bar'>
        <Button asChild variant='ghost' size='sm' className='h-7 gap-1.5 text-xs'>
          <Link to={ROUTES.ADMIN.OBSERVABILITY_WEEKLY} data-testid='admin-observability-weekly'>
            <CalendarDotsIcon className='size-3.5' />
            Weekly app usage
          </Link>
        </Button>
        <div className='relative w-56 shrink-0'>
          <MagnifyingGlassIcon className='pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground' />
          <Input
            type='search'
            value={selection.query}
            onChange={(e) => selection.setQuery(e.target.value)}
            placeholder='Find an organization'
            aria-label='Find an organization'
            className='h-7 pl-7 text-xs'
            data-testid='admin-observability-search'
          />
        </div>
        <WindowPicker days={selection.days} onChange={selection.setDays} />
      </AdminPageBar>

      <ObservabilityBrowser fleet={fleet} selection={selection} />
    </div>
  );
};

export default AdminObservability;
