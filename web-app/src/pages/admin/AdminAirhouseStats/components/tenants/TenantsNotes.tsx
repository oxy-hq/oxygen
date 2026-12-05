import type { MonitorTenantsResponse } from "@/services/api/airhouseMonitor";
import { sourceReason } from "../../format";
import { cutNote } from "../../tenantsModel";
import { OldScanNote } from "../OldScanNote";
import { ColumnSourcesNotRead } from "./ColumnSourcesNotRead";

/** What the table below does not show, each said once: no traffic columns, a cut list, unread columns. */
export const TenantsNotes = ({ data }: { data: MonitorTenantsResponse }) => (
  <>
    {data.sources.pods.state === "ok" ? null : (
      <p
        className='text-muted-foreground text-xs'
        data-testid='admin-airhouse-monitor-tenants-no-traffic'
      >
        Query columns are not shown. Pods not read. {sourceReason(data.sources.pods)}
      </p>
    )}
    {data.truncated ? (
      <p className='text-warning text-xs' data-testid='admin-airhouse-monitor-tenants-cut'>
        {cutNote(data.tenants.length, data.total)}
      </p>
    ) : null}
    <ColumnSourcesNotRead sources={data.sources} />
    <OldScanNote id='tenants' source={data.sources.health} />
  </>
);
