import { cn } from "@/libs/shadcn/utils";
import { TONE_CLASS } from "./ChartMarks";
import {
  type ChartKind,
  type ChartLayer,
  PLOT_HEIGHT,
  PLOT_WIDTH,
  xAtBar,
  xAtLine,
  yAt
} from "./chartModel";

/**
 * The vertical rule and a dot at the point the reader is on. HTML over the plot, in
 * percentages, so the dot stays round when the SVG stretches. The rule fades in over
 * 150 ms; nothing else moves.
 *
 * Bars get one dot, at the top of the stack. Lines get one per series.
 */
export const ChartCursor = ({
  kind,
  layers,
  index,
  max
}: {
  kind: ChartKind;
  layers: ChartLayer[];
  index: number;
  max: number;
}) => {
  const count = layers[0]?.values.length ?? 0;
  const x = ((kind === "bars" ? xAtBar(index, count) : xAtLine(index, count)) / PLOT_WIDTH) * 100;
  const dots =
    kind === "bars"
      ? [
          {
            id: "stack",
            tone: "ink" as const,
            value: layers.reduce((sum, layer) => sum + (layer.values[index] ?? 0), 0)
          }
        ]
      : layers.map((layer) => ({ id: layer.id, tone: layer.tone, value: layer.values[index] }));
  return (
    <div aria-hidden data-testid='admin-airhouse-monitor-chart-cursor'>
      <div
        className='pointer-events-none absolute inset-y-0 w-px bg-border opacity-100 transition-opacity duration-150 starting:opacity-0'
        style={{ left: `${x}%` }}
      />
      {dots.map((dot) =>
        dot.value === null || (kind === "bars" && dot.value <= 0) ? null : (
          <span
            key={dot.id}
            className={cn(
              "pointer-events-none absolute size-2 -translate-x-1/2 -translate-y-1/2 rounded-full bg-current ring-2 ring-background",
              TONE_CLASS[dot.tone]
            )}
            style={{ left: `${x}%`, top: `${(yAt(dot.value, max) / PLOT_HEIGHT) * 100}%` }}
          />
        )
      )}
    </div>
  );
};
