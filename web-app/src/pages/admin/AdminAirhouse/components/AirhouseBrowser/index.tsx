import { useMemo } from "react";
import type { AirhouseFleet } from "@/services/api/airhouseAdmin";
import { PathBar } from "../../../AdminCustomApps/components/AppBrowser/PathBar";
import { useRailFocus } from "../../../AdminCustomApps/components/AppBrowser/useRailFocus";
import { type AirhouseSummary, airhousePath, groupByOrg } from "../../airhouseBrowserModel";
import { type AirhouseSelection, ORG_ROW } from "../../useAirhouseSelection";
import { AirhouseDetailPane } from "./components/AirhouseDetailPane";
import { AirhouseOrgsColumn, ALL_WAREHOUSES } from "./components/AirhouseOrgsColumn";
import { AirhouseWorkspacesColumn } from "./components/AirhouseWorkspacesColumn";

/**
 * `/admin/airhouse` as a column browser, the shape `/admin/apps` and `/admin/oltp` have:
 * organizations, then the selected org's workspaces, then whatever you selected.
 *
 * The fleet's real shape is org → workspace → warehouse (one tenant per workspace). The
 * page this replaces was a single severity-sorted table keyed by workspace with the org
 * as a column, so "what does acme have?" was a filter, and every answer collapsed on the
 * next search. Here every tier stays on screen and the keys are the custom-app
 * browser's (`useColumnKeys`): ↑↓ select, → and ← move between tiers, type-ahead finds a
 * name. The table is kept, whole, as `All warehouses`.
 *
 * **Below `lg` the tiers do not render**, as on `/admin/apps`: the pane alone, with the
 * path bar as the way back up.
 */
export const AirhouseBrowser = ({
  fleet,
  summary,
  selection
}: {
  fleet: AirhouseFleet;
  summary: AirhouseSummary;
  selection: AirhouseSelection;
}) => {
  const { org: orgKey, workspace: workspaceId, query } = selection;
  const orgs = useMemo(() => groupByOrg(fleet.rows), [fleet.rows]);
  const org = orgs.find((o) => o.key === orgKey) ?? null;
  const workspace = org?.workspaces.find((w) => w.workspace_id === workspaceId) ?? null;

  const depths = useMemo(() => (org ? [0, 1] : [0]), [org]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid='admin-airhouse-browser'>
      <div className='flex min-h-0 flex-1'>
        {/* The rail yields before the pane does — the custom-app browser's measured rule. */}
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
          data-testid='admin-airhouse-browser-rail'
        >
          <AirhouseOrgsColumn
            rows={fleet.rows}
            summary={summary}
            query={query}
            selectedId={orgKey ?? ALL_WAREHOUSES}
            onSelect={(id, how) => selection.selectOrg(id === ALL_WAREHOUSES ? null : id, how)}
            onLeaveColumn={(delta) => moveFocus(0, delta)}
          />
          {org && (
            <AirhouseWorkspacesColumn
              org={org}
              query={query}
              selectedId={workspaceId ?? ORG_ROW}
              onSelect={selection.selectWorkspace}
              onLeaveColumn={(delta) => moveFocus(1, delta)}
            />
          )}
        </div>

        <div
          className='min-h-0 min-w-0 flex-1 overflow-y-auto p-6'
          data-testid='admin-airhouse-pane'
        >
          <AirhouseDetailPane
            fleet={fleet}
            query={query}
            orgKey={orgKey}
            org={org}
            workspaceId={workspaceId}
            workspace={workspace}
          />
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t'>
        <PathBar
          segments={airhousePath(org, workspace, query)}
          testId='admin-airhouse-browser-path'
        />
      </div>
    </div>
  );
};
