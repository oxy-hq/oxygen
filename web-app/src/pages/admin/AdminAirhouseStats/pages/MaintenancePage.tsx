import { useSearchParams } from "react-router-dom";
import { useMonitorMaintenance } from "@/hooks/api/airhouse/useAirhouseMonitor";
import type { MonitorMaintenance } from "@/services/api/airhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { countOf } from "../../utils";
import { MonitorLoading } from "../components/MonitorLoading";
import { MonitorSection } from "../components/MonitorSection";
import { EventsTable } from "../components/maintenance/EventsTable";
import { RunsTable } from "../components/maintenance/RunsTable";
import { TenantFilter } from "../components/maintenance/TenantFilter";
import { SourceNotRead } from "../components/SourceNotRead";
import { forTenant, tenantOptions } from "../maintenanceModel";

const RunsSection = ({
  data,
  runs,
  tenant
}: {
  data: MonitorMaintenance;
  runs: MonitorMaintenance["runs"];
  tenant: string | null;
}) => (
  <MonitorSection
    id='runs'
    title='Maintenance runs'
    trailing={runs.length > 0 ? `newest ${runs.length}` : undefined}
    info='Each run of Airhouse’s compaction. A run can exit 0 having merged nothing: the files merged and the reason it stopped are the result, not the exit code.'
  >
    {data.sources.runs.state !== "ok" ? (
      <SourceNotRead id='runs' what='Maintenance runs' source={data.sources.runs} />
    ) : (
      <RunsTable
        runs={runs}
        showTenant
        emptyTitle={
          tenant ? "No maintenance run for this tenant." : "No maintenance runs recorded."
        }
      />
    )}
  </MonitorSection>
);

/** The file sets compaction gave up on. Absent when there are none, present when unread. */
const EventsSection = ({
  data,
  events
}: {
  data: MonitorMaintenance;
  events: MonitorMaintenance["events"];
}) => {
  if (data.sources.events.state !== "ok") {
    return (
      <MonitorSection id='events' title='Files compaction gave up on'>
        <SourceNotRead
          id='events'
          what='Files compaction gave up on'
          source={data.sources.events}
        />
      </MonitorSection>
    );
  }
  if (events.length === 0) return null;
  return (
    <MonitorSection
      id='events'
      title='Files compaction gave up on'
      trailing={countOf(events.length, "file set")}
    >
      <EventsTable events={events} showTenant />
    </MonitorSection>
  );
};

/** Compaction's runs, and the file sets it has given up on, for all tenants or one. */
export const MaintenancePage = () => {
  const maintenance = useMonitorMaintenance();
  const [params, setParams] = useSearchParams();
  const tenant = params.get("tenant");
  const setTenant = (next: string | null) =>
    setParams(next ? { tenant: next } : {}, { replace: true });

  return (
    <AdminAsync
      query={maintenance}
      noun='maintenance'
      skeleton={<MonitorLoading id='maintenance' what='maintenance runs' rows={5} />}
    >
      {(data) => {
        const runs = forTenant(data.runs, tenant);
        const events = forTenant(data.events, tenant);
        return (
          <>
            <TenantFilter
              options={tenantOptions([...data.runs, ...data.events], tenant)}
              value={tenant}
              onChange={setTenant}
            />
            <RunsSection data={data} runs={runs} tenant={tenant} />
            <EventsSection data={data} events={events} />
          </>
        );
      }}
    </AdminAsync>
  );
};
