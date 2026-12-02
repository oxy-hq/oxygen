import type { UseQueryResult } from "@tanstack/react-query";
import { useMemo } from "react";
import { useRailFocus } from "@/pages/admin/AdminCustomApps/components/AppBrowser/useRailFocus";
import type { Fleet } from "@/services/api/adminObservability";
import { summarizeFleet } from "../../fleetSummary";
import type { ObservabilitySelection } from "../../useObservabilitySelection";
import { ObsFleetPane } from "./components/ObsFleetPane";
import { ObsOrgPane } from "./components/ObsOrgPane";
import { ALL_ORGS, OBS_BROWSER, ObsOrgsColumn } from "./components/ObsOrgsColumn";
import { ObsOrgsColumnState } from "./components/ObsOrgsColumnState";
import { ObsPagesColumn } from "./components/ObsPagesColumn";
import { ObsPathBar } from "./components/ObsPathBar";

/**
 * `/admin/observability` as a column browser, the shape `/admin/apps` has: organizations
 * in cost-to-serve order, then the selected org's console pages, then the page.
 *
 * It was a fleet list and a per-org console on one route, two screens: moving from one
 * org's console to the next was Back, a re-find in a ranked list folded after eleven
 * rows, and a click — and the console was one scroll of four panels, so comparing two
 * orgs' apps meant scrolling past their cost each time. Here the orgs stay on screen and
 * ↓ walks them on whatever page is open.
 *
 * **The fleet overview stays, as the pane when nothing is selected.** "Who costs most" is
 * a ranking, and the map and the ranked list answer it better than a column of names can.
 *
 * Reuses the custom-app browser's `ColumnPane`, `PathBar` and `useRailFocus`, so the
 * surfaces cannot drift apart in how a column behaves. **Below `lg` the tiers do not
 * render**: the pane alone, the overview's rows to pick an org, links for the pages, and
 * the path bar as the way back up.
 */
export const ObservabilityBrowser = ({
  fleet,
  selection
}: {
  fleet: UseQueryResult<Fleet>;
  selection: ObservabilitySelection;
}) => {
  const { orgId, page, days, query } = selection;
  const view = useMemo(() => ({ days, query }), [days, query]);
  const summary = useMemo(() => (fleet.data ? summarizeFleet(fleet.data) : null), [fleet.data]);

  const depths = useMemo(() => (orgId ? [0, 1] : [0]), [orgId]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid={OBS_BROWSER}>
      <div className='flex min-h-0 flex-1'>
        {/* The rail yields before the pane does — the custom-app browser's measured rule. */}
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
          data-testid={`${OBS_BROWSER}-rail`}
        >
          {summary ? (
            <ObsOrgsColumn
              summary={summary}
              view={view}
              page={page}
              selectedId={selection.highlightedOrgId ?? ALL_ORGS}
              onSelect={(id, how) => selection.selectOrg(id === ALL_ORGS ? null : id, how)}
              onLeaveColumn={(delta) => moveFocus(0, delta)}
            />
          ) : (
            <ObsOrgsColumnState fleet={fleet} />
          )}
          {orgId && (
            <ObsPagesColumn
              orgId={orgId}
              page={page}
              view={view}
              onSelect={selection.selectPage}
              onLeaveColumn={(delta) => moveFocus(1, delta)}
            />
          )}
        </div>

        <div
          className='min-h-0 min-w-0 flex-1 overflow-y-auto p-6'
          data-testid='admin-observability-pane'
        >
          {orgId ? (
            // Keyed on the org so a page's local state (an expanded list, a hover) does
            // not carry over to the next org.
            <ObsOrgPane key={orgId} orgId={orgId} page={page} view={view} fleet={fleet.data} />
          ) : (
            <ObsFleetPane fleet={fleet} query={query} />
          )}
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t'>
        <ObsPathBar orgId={orgId} page={page} view={view} fleet={fleet.data} />
      </div>
    </div>
  );
};
