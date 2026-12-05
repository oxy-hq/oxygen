import { useMonitorOverview } from "@/hooks/api/airhouse/useAirhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminKpiStrip } from "../../components/AdminKpiStrip";
import { MonitorLoading } from "../components/MonitorLoading";
import { OldScanNote } from "../components/OldScanNote";
import { LastHour } from "../components/overview/LastHour";
import { LastThirtyDays } from "../components/overview/LastThirtyDays";
import { NeedsAttention } from "../components/overview/NeedsAttention";
import { overviewKpis } from "../monitorModel";

/**
 * Does anything need me? The findings first, then the numbers, then the last hour and month.
 *
 * The first answer may be the quick part (see `useMonitorOverview`): traffic and the
 * last hour are drawn from it, and what the tenants' read fills is shown as still
 * being read until the full answer replaces it.
 */
export const OverviewPage = () => {
  const overview = useMonitorOverview();
  return (
    <AdminAsync
      query={overview}
      noun='the Airhouse overview'
      skeleton={<MonitorLoading id='overview' what='the overview' rows={6} />}
    >
      {(data) => (
        <>
          <NeedsAttention
            findings={data.findings}
            reading={data.sources.fleet.state === "pending"}
          />
          <AdminKpiStrip items={overviewKpis(data)} data-testid='admin-airhouse-monitor-kpis' />
          <OldScanNote id='overview' source={data.sources.health} />
          <LastHour overview={data} />
          <LastThirtyDays overview={data} />
        </>
      )}
    </AdminAsync>
  );
};
