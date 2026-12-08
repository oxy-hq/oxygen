import { Fragment } from "react";
import type { AppHealthRow, AppStorageUsageRow } from "@/types/apps";
import type { FleetColumn } from "../../fleetColumns";
import type { FleetSection } from "../../fleetSections";
import { FleetRow } from "./FleetRow";

/**
 * The fleet's rows, grouped: "Needs a look" first, then everything else. Each heading is
 * a full-width child of the fleet's one grid, so the rows under it keep its columns.
 */
export function FleetSections({
  sections,
  columns,
  healthRows,
  storage
}: {
  sections: readonly FleetSection[];
  columns: readonly FleetColumn[];
  healthRows: ReadonlyMap<string, AppHealthRow> | undefined;
  storage: ReadonlyMap<string, AppStorageUsageRow> | undefined;
}) {
  return sections.map((section) => (
    <Fragment key={section.id}>
      {section.title && (
        <div
          className='col-span-full flex items-baseline gap-2 border-b bg-muted/30 px-4 py-1.5 text-xs'
          data-testid={`admin-apps-fleet-section-${section.id}`}
        >
          <span className='font-medium text-foreground'>{section.title}</span>
          <span className='text-muted-foreground tabular-nums'>{section.apps.length}</span>
        </div>
      )}
      {section.apps.map((app) => (
        <FleetRow
          key={app.id}
          app={app}
          columns={columns}
          health={healthRows?.get(app.id)}
          storage={storage?.get(app.id)}
        />
      ))}
    </Fragment>
  ));
}
