import { cn } from "@/libs/shadcn/utils";
import {
  areaPath,
  barRects,
  type ChartKind,
  type ChartLayer,
  type ChartTone,
  linePath,
  lonePointsPath,
  PLOT_HEIGHT,
  PLOT_WIDTH
} from "./chartModel";

/** Text colour classes, so `currentColor` draws the mark in either theme. */
export const TONE_CLASS: Record<ChartTone, string> = {
  ink: "text-foreground",
  muted: "text-muted-foreground",
  danger: "text-status-error"
};

const GRID = "text-border-subtle";

/**
 * The marks, in a fixed `viewBox` the SVG stretches to its box. Strokes are
 * `non-scaling`, so stretching changes where a line goes and not how thick it is.
 * All text is HTML, drawn over this, so it never stretches.
 */
export const ChartMarks = ({
  kind,
  layers,
  max,
  compact
}: {
  kind: ChartKind;
  layers: ChartLayer[];
  max: number;
  compact: boolean;
}) => (
  <svg
    viewBox={`0 0 ${PLOT_WIDTH} ${PLOT_HEIGHT}`}
    preserveAspectRatio='none'
    aria-hidden
    className='absolute inset-0 size-full overflow-visible'
  >
    {compact ? null : (
      <>
        <GridLine y={0} />
        <GridLine y={PLOT_HEIGHT / 2} />
      </>
    )}
    <GridLine y={PLOT_HEIGHT} />
    {kind === "bars" ? (
      <Bars layers={layers} max={max} />
    ) : (
      layers.map((layer) => (
        <Line key={layer.id} layer={layer} max={max} filled={kind === "area"} />
      ))
    )}
  </svg>
);

const GridLine = ({ y }: { y: number }) => (
  <line
    x1={0}
    x2={PLOT_WIDTH}
    y1={y}
    y2={y}
    stroke='currentColor'
    strokeWidth={1}
    vectorEffect='non-scaling-stroke'
    shapeRendering='crispEdges'
    className={GRID}
  />
);

const Bars = ({ layers, max }: { layers: ChartLayer[]; max: number }) => (
  <>
    {barRects(
      layers.map((layer) => layer.values),
      max
    ).map((rect) => (
      <rect
        key={`${rect.index}-${rect.layer}`}
        x={rect.x}
        y={rect.y}
        width={rect.width}
        height={rect.height}
        fill='currentColor'
        shapeRendering='crispEdges'
        className={TONE_CLASS[layers[rect.layer].tone]}
      />
    ))}
  </>
);

const Line = ({ layer, max, filled }: { layer: ChartLayer; max: number; filled: boolean }) => (
  <g className={cn(TONE_CLASS[layer.tone])}>
    {filled ? (
      <path d={areaPath(layer.values, max)} fill='currentColor' fillOpacity={0.1} stroke='none' />
    ) : null}
    <path
      d={linePath(layer.values, max)}
      fill='none'
      stroke='currentColor'
      strokeWidth={layer.tone === "ink" ? 1.75 : 1.5}
      strokeLinejoin='round'
      strokeLinecap='round'
      vectorEffect='non-scaling-stroke'
    />
    <path
      d={lonePointsPath(layer.values, max)}
      fill='none'
      stroke='currentColor'
      strokeWidth={4}
      strokeLinecap='round'
      vectorEffect='non-scaling-stroke'
    />
  </g>
);
