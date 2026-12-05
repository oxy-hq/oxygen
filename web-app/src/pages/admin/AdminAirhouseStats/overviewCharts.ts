import type { FleetHistoryPoint, SeriesPoint } from "@/services/api/airhouseMonitor";

/** The history fields a chart reads; a tenant's points have them too. */
export type StoredPoint = Pick<FleetHistoryPoint, "t" | "bytes" | "backlog_files">;

import { formatCount } from "../utils";
import type { ChartLayer } from "./components/chart/chartModel";
import { timeLabel } from "./components/chart/chartModel";
import { formatDuration } from "./format";

/** Queries, and the part of each minute that failed or timed out on top of them. */
export function queriesLayers(points: SeriesPoint[]): ChartLayer[] {
  return [
    {
      id: "queries",
      label: "queries",
      tone: "ink",
      values: points.map((p) => Math.max(p.queries - p.failed - p.timed_out, 0))
    },
    {
      id: "failed",
      label: "failed or timed out",
      tone: "danger",
      values: points.map((p) => p.failed + p.timed_out)
    }
  ];
}

/** "14:02 · 320 queries · 2 failed" for one minute. */
export function queriesReadout(points: SeriesPoint[], intervalSecs: number) {
  return (index: number): string => {
    const p = points[index];
    return [
      timeLabel(p.t, intervalSecs),
      `${formatCount(p.queries)} ${p.queries === 1 ? "query" : "queries"}`,
      `${formatCount(p.failed + p.timed_out)} failed`
    ].join(" · ");
  };
}

/**
 * Latency is drawn on a logarithmic axis. One statement that times out at 30 s would
 * otherwise press every ordinary minute flat against the bottom. The plotted value is
 * log10 of the milliseconds, so each step up the axis is ten times slower; anything
 * under 1 ms sits on the bottom line.
 */
export const toLogMs = (ms: number | null): number | null =>
  ms === null ? null : Math.log10(Math.max(ms, 1));

/** A plotted latency value back in words: "250 ms". */
export const formatLogMs = (plotted: number): string => formatDuration(Math.round(10 ** plotted));

/**
 * The top of the latency axis: 100 ms, 10 s or about 17 minutes, whichever first covers
 * the slowest p95. An even power of ten keeps the middle tick a round time too.
 */
export function latencyAxisMax(points: SeriesPoint[]): number {
  const slowest = Math.max(
    1,
    ...points.map((p) => p.p95_ms ?? 0),
    ...points.map((p) => p.p50_ms ?? 0)
  );
  return [2, 4].find((power) => slowest <= 10 ** power) ?? 6;
}

/** p95 in ink and p50 in the lighter step. A minute with no queries has no latency: a gap. */
export function latencyLayers(points: SeriesPoint[]): ChartLayer[] {
  return [
    { id: "p95", label: "p95", tone: "ink", values: points.map((p) => toLogMs(p.p95_ms)) },
    { id: "p50", label: "p50", tone: "muted", values: points.map((p) => toLogMs(p.p50_ms)) }
  ];
}

export const storedLayers = (points: StoredPoint[]): ChartLayer[] => [
  { id: "stored", label: "stored", tone: "ink", values: points.map((p) => p.bytes) }
];

/** Files waiting. A day before Airhouse measured the backlog is a gap, not zero. */
export const backlogLayers = (points: StoredPoint[]): ChartLayer[] => [
  { id: "waiting", label: "files waiting", tone: "ink", values: points.map((p) => p.backlog_files) }
];
