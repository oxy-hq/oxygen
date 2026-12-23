import { cn } from "@/libs/shadcn/utils";
import type { MonitorPod, PodBody } from "@/services/api/airhouseMonitor";
import { AdminToneTag } from "../../../components/AdminToneTag";
import { ADMIN_TONE } from "../../../components/adminTone";
import { formatDuration } from "../../format";
import { queriesLayers, queriesReadout } from "../../overviewCharts";
import { isOlderPod, podFigures, podMeters } from "../../podsModel";
import { TimeSeriesChart } from "../chart/TimeSeriesChart";
import { Meters } from "./Meters";

const ROW = "border border-border-subtle text-xs";

/** A pod that has no body: it did not answer, or its build predates the API. */
export const PodUnavailable = ({
  name,
  error,
  id
}: {
  name: string;
  error: string;
  id: string;
}) => (
  <div
    data-testid={`admin-airhouse-monitor-pod-${id}`}
    className={cn(ROW, "flex flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2.5")}
  >
    <span className='font-medium font-mono'>{name}</span>
    {isOlderPod(error) ? (
      <span className='text-muted-foreground'>{error}</span>
    ) : (
      <>
        <AdminToneTag problem={{ label: "no answer", tone: "danger" }} />
        <span className='min-w-0 break-words text-muted-foreground'>{error}</span>
      </>
    )}
  </div>
);

const Header = ({ pod, address }: { pod: PodBody; address: string }) => {
  const breaker = pod.process.circuit_breaker.state;
  return (
    <div className='flex flex-wrap items-center gap-x-3 gap-y-1 border-border-subtle border-b px-3 py-2'>
      <span className='font-medium font-mono'>{pod.name ?? address}</span>
      <span className='font-mono text-muted-foreground'>{pod.version ?? "version not read"}</span>
      <span className='text-muted-foreground tabular-nums'>
        up {formatDuration(pod.process.uptime_secs * 1000)}
      </span>
      {breaker === "closed" ? null : (
        <AdminToneTag
          problem={{ label: `circuit breaker ${breaker.replace("_", " ")}`, tone: "danger" }}
        />
      )}
      {pod.process.draining ? <span className={ADMIN_TONE.warn.text}>draining</span> : null}
      <span className='ml-auto font-mono text-subtle-foreground'>{address}</span>
    </div>
  );
};

/** One pod: its limits, a line of numbers, and its last hour of queries. */
export const PodRow = ({
  entry,
  max
}: {
  entry: MonitorPod & { pod: PodBody };
  /** The y maximum every pod's bars share. */
  max: number;
}) => {
  const { pod, address } = entry;
  const points = pod.series.points;
  return (
    <div data-testid={`admin-airhouse-monitor-pod-${address}`} className={cn(ROW, "@container")}>
      <Header pod={pod} address={address} />
      {/* Side by side only when the card itself has room for both: the page's two
          sidebars leave it about 33rem in a 64rem window, where the meters (17rem at
          their narrowest) and the chart (22rem) overlapped. */}
      <div
        data-testid={`admin-airhouse-monitor-pod-body-${address}`}
        className='grid @3xl:grid-cols-[minmax(0,1fr)_minmax(0,22rem)] gap-4 p-3'
      >
        <div className='space-y-3'>
          <Meters meters={podMeters(pod)} />
          <dl className='flex flex-wrap gap-x-4 gap-y-1'>
            {podFigures(pod).map((figure) => (
              <div key={figure.id} className='flex gap-1.5'>
                <dd className='order-2 tabular-nums'>{figure.value}</dd>
                <dt className='order-1 text-muted-foreground'>{figure.label}</dt>
              </div>
            ))}
          </dl>
        </div>
        <TimeSeriesChart
          id={`pod-${address}`}
          title='Queries, last hour'
          kind='bars'
          compact
          max={max}
          times={points.map((p) => p.t)}
          intervalSecs={pod.series.interval_secs}
          layers={queriesLayers(points)}
          format={(n) => String(n)}
          readout={queriesReadout(points, pod.series.interval_secs)}
        />
      </div>
    </div>
  );
};
