import { Skeleton } from "@/components/ui/shadcn/skeleton";
import type { MonitorOverview } from "@/services/api/airhouseMonitor";
import { HistoryCharts } from "../HistoryCharts";
import { ReadingNote } from "../MonitorLoading";
import { MonitorSection } from "../MonitorSection";
import { SourceNotRead } from "../SourceNotRead";

/** The history, or what stands in its place: still being read, not read, or none yet. */
const History = ({ overview }: { overview: MonitorOverview }) => {
  const { history, sources } = overview;
  const points = history?.points ?? [];
  if (sources.history.state === "pending") {
    return (
      <div className='space-y-2'>
        <ReadingNote id='last-30-days'>Reading 30 days of history from Airhouse.</ReadingNote>
        <Skeleton className='h-40 w-full' />
      </div>
    );
  }
  if (sources.history.state !== "ok") {
    return <SourceNotRead id='last-30-days' what='History' source={sources.history} />;
  }
  if (points.length === 0) {
    return (
      <p
        className='text-muted-foreground text-xs'
        data-testid='admin-airhouse-monitor-history-empty'
      >
        History starts once Airhouse records its first hourly snapshot.
      </p>
    );
  }
  return <HistoryCharts points={points} intervalSecs={history?.interval_secs ?? 86_400} />;
};

/** 30 days of Airhouse's own daily snapshots of storage and compaction. */
export const LastThirtyDays = ({ overview }: { overview: MonitorOverview }) => (
  <MonitorSection
    id='last-30-days'
    title='Last 30 days'
    info='The last snapshot of each UTC day, which Airhouse records every hour. Times are UTC.'
  >
    <History overview={overview} />
  </MonitorSection>
);
