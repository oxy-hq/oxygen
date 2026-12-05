import type { MonitorTenantDetail } from "@/services/api/airhouseMonitor";
import { HistoryCharts } from "../HistoryCharts";
import { MonitorSection } from "../MonitorSection";
import { SourceNotRead } from "../SourceNotRead";

/** The tenant's storage and compaction backlog, one point a day for 30 days. */
export const TenantHistory = ({ detail }: { detail: MonitorTenantDetail }) => {
  const { history, sources } = detail;
  const points = history?.points ?? [];
  return (
    <MonitorSection
      id='history'
      title='History'
      info='The last snapshot of each UTC day, which Airhouse records every hour. Times are UTC.'
    >
      {sources.history.state !== "ok" ? (
        <SourceNotRead id='history' what='History' source={sources.history} />
      ) : points.length === 0 ? (
        <p
          className='text-muted-foreground text-xs'
          data-testid='admin-airhouse-monitor-history-empty'
        >
          History starts once Airhouse records its first hourly snapshot.
        </p>
      ) : (
        <HistoryCharts
          points={points}
          intervalSecs={history?.interval_secs ?? 86_400}
          storedTitle='Stored, last 30 days'
        />
      )}
    </MonitorSection>
  );
};
