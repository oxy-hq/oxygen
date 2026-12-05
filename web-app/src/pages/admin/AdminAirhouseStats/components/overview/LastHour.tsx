import type { MonitorOverview } from "@/services/api/airhouseMonitor";
import { formatCount } from "../../../utils";
import {
  formatLogMs,
  latencyAxisMax,
  latencyLayers,
  queriesLayers,
  queriesReadout
} from "../../overviewCharts";
import { TimeSeriesChart } from "../chart/TimeSeriesChart";
import { MonitorSection } from "../MonitorSection";
import { SourceNotRead } from "../SourceNotRead";

/** The last hour of traffic, from the pods' own per-minute counters. */
export const LastHour = ({ overview }: { overview: MonitorOverview }) => {
  const { series, sources } = overview;
  const points = series?.points ?? [];
  const intervalSecs = series?.interval_secs ?? 60;
  const times = points.map((p) => p.t);
  return (
    <MonitorSection
      id='last-hour'
      title='Last hour'
      info='One point per minute, summed over every pod that answered. Times are UTC. A pod keeps the last hour in memory, so a restart shortens it.'
    >
      {sources.pods.state !== "ok" ? (
        <SourceNotRead id='last-hour' what='Last hour' source={sources.pods} />
      ) : (
        <div className='grid gap-6 lg:grid-cols-2'>
          <TimeSeriesChart
            id='queries'
            title='Queries per minute'
            info='Queries finished in each minute. The part that failed or timed out is drawn on top.'
            kind='bars'
            times={times}
            intervalSecs={intervalSecs}
            layers={queriesLayers(points)}
            format={formatCount}
            scale='integer'
            readout={queriesReadout(points, intervalSecs)}
          />
          <TimeSeriesChart
            id='latency'
            title='Latency'
            info='The axis is logarithmic: each step up is ten times slower, so one timeout does not flatten the rest. Each value is the upper edge of the histogram bucket the percentile falls in; p95 is the slowest pod’s. A minute with no queries has no line.'
            kind='line'
            times={times}
            intervalSecs={intervalSecs}
            layers={latencyLayers(points)}
            format={formatLogMs}
            max={latencyAxisMax(points)}
            directLabels
          />
        </div>
      )}
    </MonitorSection>
  );
};
