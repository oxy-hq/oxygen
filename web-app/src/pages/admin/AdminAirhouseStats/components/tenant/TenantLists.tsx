import type { MonitorTenantDetail } from "@/services/api/airhouseMonitor";
import { countOf } from "../../../utils";
import { MonitorSection } from "../MonitorSection";
import { EventsTable } from "../maintenance/EventsTable";
import { RunsTable } from "../maintenance/RunsTable";
import { SourceNotRead } from "../SourceNotRead";
import { TenantSchemas } from "./TenantSchemas";
import { TenantTables } from "./TenantTables";

/** The tables, with a table of schemas above them when the tenant has more than one. */
export const TenantTablesSection = ({ detail }: { detail: MonitorTenantDetail }) => {
  const { tables, schemas, sources } = detail;
  return (
    <MonitorSection
      id='tables'
      title='Tables'
      trailing={tables ? countOf(tables.length, "table") : undefined}
    >
      {tables === null ? (
        <SourceNotRead id='tables' what='Tables' source={sources.usage} />
      ) : (
        <div className='space-y-3'>
          {schemas && schemas.length > 1 ? <TenantSchemas schemas={schemas} /> : null}
          <TenantTables tables={tables} />
        </div>
      )}
    </MonitorSection>
  );
};

export const TenantRunsSection = ({ detail }: { detail: MonitorTenantDetail }) => (
  <MonitorSection id='runs' title='Maintenance runs'>
    {detail.runs === null ? (
      <SourceNotRead id='runs' what='Maintenance runs' source={detail.sources.runs} />
    ) : (
      <RunsTable runs={detail.runs} showTenant={false} />
    )}
  </MonitorSection>
);

/** Left out when compaction gave up on nothing; says so when the list was not read. */
export const TenantEventsSection = ({ detail }: { detail: MonitorTenantDetail }) => {
  const { events, sources } = detail;
  if (events !== null && events.length === 0) return null;
  return (
    <MonitorSection
      id='events'
      title='Files compaction gave up on'
      trailing={events ? countOf(events.length, "file set") : undefined}
    >
      {events === null ? (
        <SourceNotRead id='events' what='Files compaction gave up on' source={sources.events} />
      ) : (
        <EventsTable events={events} showTenant={false} />
      )}
    </MonitorSection>
  );
};
