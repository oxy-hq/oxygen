import { formatCount } from "../../utils";
import { formatBytes } from "../format";
import { backlogLayers, type StoredPoint, storedLayers } from "../overviewCharts";
import { TimeSeriesChart } from "./chart/TimeSeriesChart";

/** What is stored and how many files wait for compaction, one point per day. */
export const HistoryCharts = ({
  points,
  intervalSecs,
  storedTitle = "Stored"
}: {
  points: StoredPoint[];
  intervalSecs: number;
  storedTitle?: string;
}) => (
  <div className='grid gap-6 lg:grid-cols-2'>
    <TimeSeriesChart
      id='stored'
      title={storedTitle}
      kind='area'
      times={points.map((p) => p.t)}
      intervalSecs={intervalSecs}
      layers={storedLayers(points)}
      format={formatBytes}
      scale='bytes'
    />
    <TimeSeriesChart
      id='waiting'
      title='Files waiting for compaction'
      kind='line'
      times={points.map((p) => p.t)}
      intervalSecs={intervalSecs}
      layers={backlogLayers(points)}
      format={formatCount}
      scale='integer'
    />
  </div>
);
