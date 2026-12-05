import { cn } from "@/libs/shadcn/utils";
import { TONE_CLASS } from "./ChartMarks";
import { type ChartLayer, lastValue, PLOT_HEIGHT, spreadLabels, yAt, yTicks } from "./chartModel";

const QUIET = "text-xs text-subtle-foreground tabular-nums";

/** Zero, half and the maximum, in the gutter left of the plot. */
export const YLabels = ({ max, format }: { max: number; format: (n: number) => string }) => (
  <>
    {yTicks(max).map((tick) => (
      <span
        key={tick}
        data-testid='admin-airhouse-monitor-chart-ytick'
        className={cn("absolute right-full mr-2 -translate-y-1/2 whitespace-nowrap", QUIET)}
        style={{ top: `${(yAt(tick, max) / PLOT_HEIGHT) * 100}%` }}
      >
        {format(tick)}
      </span>
    ))}
  </>
);

/** The first, middle and last time, under the plot. */
export const XLabels = ({ labels }: { labels: string[] }) => (
  <div className={cn("relative mt-1 h-4", QUIET)} aria-hidden>
    {labels.map((label, i) => (
      <span
        // biome-ignore lint/suspicious/noArrayIndexKey: three fixed positions
        key={i}
        className={cn(
          "absolute whitespace-nowrap",
          i === 0 ? "left-0" : i === labels.length - 1 ? "right-0" : "-translate-x-1/2"
        )}
        style={i === 0 || i === labels.length - 1 ? undefined : { left: "50%" }}
      >
        {label}
      </span>
    ))}
  </div>
);

/** A name at the right end of each line, so the legend is not needed to read it. */
export const DirectLabels = ({ layers, max }: { layers: ChartLayer[]; max: number }) => {
  const ends = layers.map((layer) => {
    const last = lastValue(layer.values);
    return last ? (yAt(last.value, max) / PLOT_HEIGHT) * 100 : null;
  });
  const placed = spreadLabels(
    ends.map((e) => e ?? 0),
    11
  );
  return (
    <>
      {layers.map((layer, i) =>
        ends[i] === null ? null : (
          <span
            key={layer.id}
            data-testid={`admin-airhouse-monitor-chart-end-${layer.id}`}
            className={cn(
              "absolute left-full ml-1.5 -translate-y-1/2 whitespace-nowrap font-medium text-xs",
              TONE_CLASS[layer.tone]
            )}
            style={{ top: `${placed[i]}%` }}
          >
            {layer.label}
          </span>
        )
      )}
    </>
  );
};

/** A swatch and a name per series, for a chart that draws more than one. */
export const Legend = ({ layers }: { layers: ChartLayer[] }) => (
  <ul className='flex flex-wrap items-center gap-x-3 text-muted-foreground text-xs'>
    {layers.map((layer) => (
      <li key={layer.id} className='flex items-center gap-1.5'>
        <span
          aria-hidden
          className={cn("inline-block h-0.5 w-3 bg-current", TONE_CLASS[layer.tone])}
        />
        {layer.label}
      </li>
    ))}
  </ul>
);
