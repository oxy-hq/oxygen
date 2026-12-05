import type { ReactNode } from "react";
import { Legend } from "./ChartAxes";
import { ChartHeader } from "./ChartHeader";
import { ChartPlot } from "./ChartPlot";
import { ChartTable } from "./ChartTable";
import {
  type AxisScale,
  type ChartKind,
  type ChartLayer,
  dataMax,
  defaultReadout,
  describeSeries,
  latestSummaries,
  niceMax,
  timeLabel
} from "./chartModel";
import { useChartCursor } from "./useChartCursor";

export interface TimeSeriesChartProps {
  /** Keys the test ids. */
  id: string;
  title: string;
  /** How the series is measured, behind an ⓘ beside the title. */
  info?: ReactNode;
  kind: ChartKind;
  /** One ISO time per point, oldest first. */
  times: string[];
  intervalSecs: number;
  layers: ChartLayer[];
  /** Formats a y value for the axis and the default readout. */
  format: (n: number) => string;
  scale?: AxisScale;
  /** The text for point `index` in the header row. Default: time and each layer's value. */
  readout?: (index: number) => string;
  /** A y maximum fixed by the caller, so several charts share one scale. */
  max?: number;
  /** Name each line at its right end. */
  directLabels?: boolean;
  /** A small chart with no axis text: for a list of pods that compare. */
  compact?: boolean;
}

/**
 * One time-series chart, in SVG, with no library. Geometry is in `chartModel`;
 * this draws it. Moving the pointer over the plot, or the arrow keys on it, reads
 * out one point in the header row. A point with no value is a gap.
 */
export const TimeSeriesChart = (props: TimeSeriesChartProps) => {
  const { id, title, kind, times, intervalSecs, layers, format } = props;
  const count = times.length;
  const cursor = useChartCursor(count, kind === "bars");
  const max =
    props.max ??
    niceMax(
      dataMax(
        layers.map((l) => l.values),
        kind === "bars"
      ),
      props.scale
    );
  const labels = times.map((t) => timeLabel(t, intervalSecs));
  const at = cursor.index;
  const readout =
    at === null ? "" : (props.readout?.(at) ?? defaultReadout(labels[at], layers, at, format));
  const enough = count >= 2;

  return (
    <figure data-testid={`admin-airhouse-monitor-chart-${id}`} className='m-0 min-w-0 space-y-1.5'>
      <ChartHeader id={id} title={title} info={props.info} readout={readout} />
      {enough && layers.length > 1 && !props.directLabels ? <Legend layers={layers} /> : null}
      <ChartPlot
        id={id}
        kind={kind}
        layers={layers}
        times={times}
        intervalSecs={intervalSecs}
        max={max}
        format={format}
        label={describeSeries(
          title,
          enough ? [labels[0], labels[count - 1]] : [],
          latestSummaries(layers, format)
        )}
        cursor={cursor}
        compact={props.compact ?? false}
        directLabels={props.directLabels ?? false}
      />
      {enough ? (
        <ChartTable caption={title} labels={labels} layers={layers} format={format} />
      ) : null}
    </figure>
  );
};
