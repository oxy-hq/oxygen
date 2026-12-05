import { cn } from "@/libs/shadcn/utils";
import { DirectLabels, XLabels, YLabels } from "./ChartAxes";
import { ChartCursor } from "./ChartCursor";
import { ChartMarks } from "./ChartMarks";
import { axisLabels, type ChartKind, type ChartLayer } from "./chartModel";
import type { useChartCursor } from "./useChartCursor";

/** What is drawn over the marks once there are two points to draw: labels and the cursor. */
const Overlays = ({
  kind,
  layers,
  max,
  format,
  cursorIndex,
  compact,
  directLabels
}: {
  kind: ChartKind;
  layers: ChartLayer[];
  max: number;
  format: (n: number) => string;
  cursorIndex: number | null;
  compact: boolean;
  directLabels: boolean;
}) => (
  <>
    {compact ? null : <YLabels max={max} format={format} />}
    {directLabels ? <DirectLabels layers={layers} max={max} /> : null}
    {cursorIndex === null ? null : (
      <ChartCursor kind={kind} layers={layers} index={cursorIndex} max={max} />
    )}
  </>
);

const NotEnough = ({ id }: { id: string }) => (
  <p
    data-testid={`admin-airhouse-monitor-chart-${id}-empty`}
    className='absolute inset-0 flex items-center justify-center text-subtle-foreground text-xs'
  >
    Not enough data yet
  </p>
);

/** Room for the y labels at the left, and for the line names at the right. */
const gutters = (compact: boolean, directLabels: boolean) =>
  cn(compact ? "" : "pt-2 pl-14", directLabels && "pr-14");

const plotBox = (compact: boolean) =>
  cn(
    "relative focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring",
    compact ? "h-12" : "h-[140px]"
  );

/**
 * The plot and its axes. The whole box is the pointer's target and the keyboard's
 * focus, so a point is reachable anywhere along its x, not only over a mark.
 */
export const ChartPlot = ({
  id,
  kind,
  layers,
  times,
  intervalSecs,
  max,
  format,
  label,
  cursor,
  compact,
  directLabels
}: {
  id: string;
  kind: ChartKind;
  layers: ChartLayer[];
  times: string[];
  intervalSecs: number;
  max: number;
  format: (n: number) => string;
  /** The plot's accessible name. */
  label: string;
  cursor: ReturnType<typeof useChartCursor>;
  compact: boolean;
  directLabels: boolean;
}) => {
  const enough = times.length >= 2;
  return (
    <div className={gutters(compact, directLabels)}>
      <div
        // `application`: the plot reads one point per arrow key, which a plain image does not.
        role='application'
        aria-label={label}
        tabIndex={enough ? 0 : -1}
        data-testid={`admin-airhouse-monitor-chart-${id}-plot`}
        className={plotBox(compact)}
        {...(enough ? cursor : {})}
      >
        <ChartMarks kind={kind} layers={enough ? layers : []} max={max} compact={compact} />
        {enough ? (
          <Overlays
            kind={kind}
            layers={layers}
            max={max}
            format={format}
            cursorIndex={cursor.index}
            compact={compact}
            directLabels={directLabels}
          />
        ) : (
          <NotEnough id={id} />
        )}
      </div>
      {enough && !compact ? <XLabels labels={axisLabels(times, intervalSecs)} /> : null}
    </div>
  );
};
