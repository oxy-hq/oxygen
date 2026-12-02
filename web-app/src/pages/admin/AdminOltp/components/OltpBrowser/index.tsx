import { useMemo } from "react";
import type { OltpTenantRow } from "@/services/api/oltp";
import { PathBar } from "../../../AdminCustomApps/components/AppBrowser/PathBar";
import { useRailFocus } from "../../../AdminCustomApps/components/AppBrowser/useRailFocus";
import { DATABASE_ROW, type FleetSummary, isProvisioned, oltpPath } from "../../oltpBrowserModel";
import type { OltpSelection } from "../../useOltpSelection";
import { OltpDetailPane } from "./components/OltpDetailPane";
import { ALL_DATABASES, OltpOrgsColumn } from "./components/OltpOrgsColumn";
import { OltpSchemasColumn } from "./components/OltpSchemasColumn";

/**
 * `/admin/oltp` as a column browser, the shape `/admin/apps` already has: organizations,
 * then the selected org's database and its schemas, then whatever you selected.
 *
 * The fleet's real shape is org → database → schema. The page this replaces showed it as
 * a list beside a panel, and a schema was a chip inside that panel; moving from acme's
 * `app_bookings` to globex's took a close, a scan and a click per tier. Here every tier
 * stays on screen, and the keys are the custom-app browser's (`useColumnKeys`): ↑↓ select,
 * → and ← move between tiers, type-ahead finds a name.
 *
 * It reuses that browser's `ColumnPane`, `PathBar` and `useRailFocus` rather than copying
 * them, so the two surfaces cannot drift apart in how a column behaves.
 *
 * **Below `lg` the tiers do not render**, as on `/admin/apps`: the pane alone, with the
 * path bar as the way back up. The overview's rows still select an org.
 */
export const OltpBrowser = ({
  rows,
  summary,
  selection
}: {
  rows: readonly OltpTenantRow[];
  summary: FleetSummary;
  selection: OltpSelection;
}) => {
  const { org: orgId, schema, query } = selection;
  const org = rows.find((r) => r.org_id === orgId) ?? null;
  const showSchemas = Boolean(org && isProvisioned(org));

  const depths = useMemo(() => (showSchemas ? [0, 1] : [0]), [showSchemas]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <div className='flex min-h-0 flex-1 flex-col' data-testid='admin-oltp-browser'>
      <div className='flex min-h-0 flex-1'>
        {/* The rail yields before the pane does — the custom-app browser's measured rule. */}
        <div
          ref={railRef}
          className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
          data-testid='admin-oltp-browser-rail'
        >
          <OltpOrgsColumn
            rows={rows}
            summary={summary}
            query={query}
            selectedId={orgId ?? ALL_DATABASES}
            onSelect={(id, how) => selection.selectOrg(id === ALL_DATABASES ? null : id, how)}
            onLeaveColumn={(delta) => moveFocus(0, delta)}
          />
          {org && showSchemas && (
            <OltpSchemasColumn
              row={org}
              query={query}
              selectedId={schema ?? DATABASE_ROW}
              onSelect={selection.selectSchema}
              onLeaveColumn={(delta) => moveFocus(1, delta)}
            />
          )}
        </div>

        <div className='min-h-0 min-w-0 flex-1 overflow-y-auto p-6' data-testid='admin-oltp-pane'>
          <OltpDetailPane
            rows={rows}
            summary={summary}
            query={query}
            orgId={orgId}
            org={org}
            schema={schema}
            onSelectOrg={selection.selectOrg}
          />
        </div>
      </div>

      <div className='flex shrink-0 items-center border-t'>
        <PathBar segments={oltpPath(org, schema, query)} testId='admin-oltp-browser-path' />
      </div>
    </div>
  );
};
