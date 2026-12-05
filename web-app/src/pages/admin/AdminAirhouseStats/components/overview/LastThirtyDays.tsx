import type { MonitorOverview } from "@/services/api/airhouseMonitor";
import { HistoryCharts } from "../HistoryCharts";
import { MonitorSection } from "../MonitorSection";
import { SourceNotRead } from "../SourceNotRead";

/** 30 days of Airhouse's own daily snapshots of storage and compaction. */
export const LastThirtyDays = ({ overview }: { overview: MonitorOverview }) => {
  const { history, sources } = overview;
  const points = history?.points ?? [];
  return (
    <MonitorSection
      id='last-30-days'
      title='Last 30 days'
      info='The last snapshot of each UTC day, which Airhouse records every hour. Times are UTC.'
    >
      {sources.history.state !== "ok" ? (
        <SourceNotRead id='last-30-days' what='History' source={sources.history} />
      ) : points.length === 0 ? (
        <p
          className='text-muted-foreground text-xs'
          data-testid='admin-airhouse-monitor-history-empty'
        >
          History starts once Airhouse records its first hourly snapshot.
        </p>
      ) : (
        <HistoryCharts points={points} intervalSecs={history?.interval_secs ?? 86_400} />
      )}
    </MonitorSection>
  );
};
