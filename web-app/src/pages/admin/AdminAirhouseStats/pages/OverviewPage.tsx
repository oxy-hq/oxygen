import { useMonitorOverview } from "@/hooks/api/airhouse/useAirhouseMonitor";
import { AdminAsync } from "../../components/AdminAsync";
import { AdminKpiStrip } from "../../components/AdminKpiStrip";
import { LastHour } from "../components/overview/LastHour";
import { LastThirtyDays } from "../components/overview/LastThirtyDays";
import { NeedsAttention } from "../components/overview/NeedsAttention";
import { overviewKpis } from "../monitorModel";

/** Does anything need me? The findings first, then the numbers, then the last hour and month. */
export const OverviewPage = () => {
  const overview = useMonitorOverview();
  return (
    <AdminAsync query={overview} noun='the Airhouse overview' rows={6}>
      {(data) => (
        <>
          <NeedsAttention findings={data.findings} />
          <AdminKpiStrip items={overviewKpis(data)} data-testid='admin-airhouse-monitor-kpis' />
          <LastHour overview={data} />
          <LastThirtyDays overview={data} />
        </>
      )}
    </AdminAsync>
  );
};
