/**
 * The geometry of the time-series chart, as pure functions. The component only draws
 * what these return.
 *
 * Marks live in a fixed `viewBox` of PLOT_WIDTH x PLOT_HEIGHT that the SVG stretches
 * to its box (`preserveAspectRatio='none'`), so no function here knows the real pixel
 * size. The width is close to a typical plot, so one unit is about one pixel and the
 * one-unit gap between bars is about a pixel.
 */
export const PLOT_WIDTH = 600;
export const PLOT_HEIGHT = 140;

export type ChartKind = "bars" | "line" | "area";

/** Ink is the data; muted is its lighter step; danger is only for something wrong. */
export type ChartTone = "ink" | "muted" | "danger";

/** One series. Bars stack their layers, bottom first; lines overlay them. */
export interface ChartLayer {
  id: string;
  label: string;
  values: (number | null)[];
  tone: ChartTone;
}

/** How a y axis rounds its maximum: to 1, 2, 5; to whole numbers; or to a binary unit. */
export type AxisScale = "decimal" | "integer" | "bytes";

const roundTo = (n: number) => Math.round(n * 100) / 100;

function niceDecimal(max: number): number {
  const exponent = 10 ** Math.floor(Math.log10(max));
  const fraction = max / exponent;
  const step = [1, 2, 5, 10].find((s) => fraction <= s) ?? 10;
  return step * exponent;
}

/**
 * The smallest "round" number at or above `max`, so the axis reads 0, half, max.
 * `integer` keeps the middle tick whole (0, 1, 2, never 0.5); `bytes` rounds within
 * the binary unit the value is in (KiB, MiB, GiB).
 */
export function niceMax(max: number, scale: AxisScale = "decimal"): number {
  if (!Number.isFinite(max) || max <= 0) return scale === "integer" ? 2 : 1;
  if (scale === "integer" && max <= 10) return [2, 4, 6, 8, 10].find((s) => max <= s) ?? 10;
  if (scale === "bytes" && max >= 1024) {
    const unit = 1024 ** Math.floor(Math.log(max) / Math.log(1024));
    return niceDecimal(max / unit) * unit;
  }
  return niceDecimal(max);
}

/** The three y labels: zero, half, the maximum. */
export const yTicks = (max: number): number[] => [0, max / 2, max];

export const xAtLine = (index: number, count: number): number =>
  count <= 1 ? 0 : (index / (count - 1)) * PLOT_WIDTH;

export const xAtBar = (index: number, count: number): number =>
  count <= 0 ? 0 : ((index + 0.5) * PLOT_WIDTH) / count;

/** A value's height from the top of the plot. Clamped, so a value past the max stays in. */
export const yAt = (value: number, max: number): number =>
  PLOT_HEIGHT - Math.min(Math.max(value / max, 0), 1) * PLOT_HEIGHT;

/** Where the pointer is, as a share of the plot width, to the point it is nearest. */
export function nearestIndex(fraction: number, count: number, bars: boolean): number {
  if (count <= 0 || !Number.isFinite(fraction)) return -1;
  const clamped = Math.min(Math.max(fraction, 0), 1);
  const raw = bars ? Math.floor(clamped * count) : Math.round(clamped * (count - 1));
  return Math.min(raw, count - 1);
}

/** Runs of consecutive points that have a value. A `null` ends a run: it is a gap, not zero. */
export function runs(values: (number | null)[]): { start: number; values: number[] }[] {
  const found: { start: number; values: number[] }[] = [];
  let current: { start: number; values: number[] } | null = null;
  values.forEach((value, index) => {
    if (value === null) {
      current = null;
      return;
    }
    if (!current) {
      current = { start: index, values: [] };
      found.push(current);
    }
    current.values.push(value);
  });
  return found;
}

const point = (index: number, value: number, count: number, max: number) =>
  `${roundTo(xAtLine(index, count))} ${roundTo(yAt(value, max))}`;

/** One path with a sub-path per run, so a gap in the data is a gap in the line. */
export function linePath(values: (number | null)[], max: number): string {
  return runs(values)
    .map((run) => {
      const [first, ...rest] = run.values.map((v, i) =>
        point(run.start + i, v, values.length, max)
      );
      // A lone point draws as a dot (a zero-length segment with round caps).
      return `M${first}${rest.length > 0 ? rest.map((p) => `L${p}`).join("") : `L${first}`}`;
    })
    .join("");
}

/**
 * The points that have a gap on both sides, as zero-length segments. Drawn with a wider
 * round-capped stroke, so a minute of traffic between two quiet ones is a dot the reader
 * can see, not a speck the width of the line.
 */
export function lonePointsPath(values: (number | null)[], max: number): string {
  return runs(values)
    .filter((run) => run.values.length === 1)
    .map((run) => {
      const at = point(run.start, run.values[0], values.length, max);
      return `M${at}L${at}`;
    })
    .join("");
}

/** The fill under a line, closed down to the baseline, one shape per run. */
export function areaPath(values: (number | null)[], max: number): string {
  return runs(values)
    .filter((run) => run.values.length > 1)
    .map((run) => {
      const top = run.values.map((v, i) => point(run.start + i, v, values.length, max));
      const lastX = roundTo(xAtLine(run.start + run.values.length - 1, values.length));
      const firstX = roundTo(xAtLine(run.start, values.length));
      return `M${firstX} ${PLOT_HEIGHT}L${top.join("L")}L${lastX} ${PLOT_HEIGHT}Z`;
    })
    .join("");
}

export interface BarRect {
  x: number;
  y: number;
  width: number;
  height: number;
  /** Which layer of the stack, bottom first. */
  layer: number;
  index: number;
}

/**
 * Stacked bars, one slot per point with a `gap` between neighbours. A layer's value
 * of `null` or zero draws nothing; a bar of a non-zero value is at least one unit tall,
 * so a single failure among thousands of queries is still there.
 */
export function barRects(layers: (number | null)[][], max: number, gap = 1): BarRect[] {
  const count = layers[0]?.length ?? 0;
  const slot = PLOT_WIDTH / Math.max(count, 1);
  const rects: BarRect[] = [];
  for (let index = 0; index < count; index += 1) {
    let top = PLOT_HEIGHT;
    layers.forEach((layer, layerIndex) => {
      const value = layer[index] ?? 0;
      if (value <= 0) return;
      const height = Math.max(Math.round(Math.min(value / max, 1) * PLOT_HEIGHT), 1);
      top -= height;
      rects.push({
        x: roundTo(index * slot + gap / 2),
        y: roundTo(top),
        width: roundTo(Math.max(slot - gap, 1)),
        height,
        layer: layerIndex,
        index
      });
    });
  }
  return rects;
}

/** The tallest point: the largest single value, or the largest stack when `stacked`. */
export function dataMax(layers: (number | null)[][], stacked: boolean): number {
  const count = layers[0]?.length ?? 0;
  let max = 0;
  for (let i = 0; i < count; i += 1) {
    const values = layers.map((layer) => layer[i] ?? 0);
    max = Math.max(max, stacked ? values.reduce((a, b) => a + b, 0) : Math.max(...values));
  }
  return max;
}

const DAY_MONTH = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  timeZone: "UTC"
});

/** "14:02" for a minute series, "4 Dec" for a daily one: UTC, as the page header says. */
export function timeLabel(iso: string, intervalSecs: number): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return intervalSecs >= 86_400 ? DAY_MONTH.format(d) : d.toISOString().slice(11, 16);
}

/** The three x labels: first point, middle point, last point. */
export function axisLabels(times: string[], intervalSecs: number): string[] {
  if (times.length === 0) return [];
  const at = (i: number) => timeLabel(times[i], intervalSecs);
  return [at(0), at(Math.floor((times.length - 1) / 2)), at(times.length - 1)];
}

/**
 * Tops (percent from the plot's top) for labels that sit at the end of lines, pushed
 * apart so two lines that end close together do not print on top of each other.
 * Returned in the order given.
 */
export function spreadLabels(tops: number[], minGap: number): number[] {
  const order = tops.map((top, index) => ({ top, index })).sort((a, b) => a.top - b.top);
  for (let i = 1; i < order.length; i += 1) {
    order[i].top = Math.max(order[i].top, order[i - 1].top + minGap);
  }
  const spread = tops.slice();
  for (const { top, index } of order) spread[index] = top;
  return spread;
}

/** What a screen reader says for the plot: the series, its range, its latest values. */
export function describeSeries(name: string, labels: string[], latest: string[]): string {
  const range = labels.length > 0 ? `, ${labels[0]} to ${labels[labels.length - 1]}` : "";
  return `${name}${range}${latest.length > 0 ? `, latest ${latest.join(", ")}` : ""}`;
}

/** The newest point of a series that has a value, with where it is. */
export function lastValue(values: (number | null)[]): { index: number; value: number } | null {
  for (let index = values.length - 1; index >= 0; index -= 1) {
    const value = values[index];
    if (value !== null) return { index, value };
  }
  return null;
}

/** "queries 20" for each layer's newest value, or "queries no data" when it has none. */
export function latestSummaries(layers: ChartLayer[], format: (n: number) => string): string[] {
  return layers.map((layer) => {
    const last = lastValue(layer.values);
    return `${layer.label} ${last ? format(last.value) : "no data"}`;
  });
}

/** "14:02 · 320 queries · no data failed" for one point. A gap reads "no data", never 0. */
export function defaultReadout(
  label: string,
  layers: ChartLayer[],
  index: number,
  format: (n: number) => string
): string {
  const parts = layers.map((layer) => {
    const value = layer.values[index];
    return `${value === null ? "no data" : format(value)} ${layer.label}`;
  });
  return [label, ...parts].join(" · ");
}
