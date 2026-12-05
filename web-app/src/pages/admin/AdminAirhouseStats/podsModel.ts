import type { MonitorPool, PodBody } from "@/services/api/airhouseMonitor";
import { formatCount } from "../utils";
import { niceMax } from "./components/chart/chartModel";
import { formatBytes, formatPercent } from "./format";

/** A meter takes the warning tone from this share of its limit. */
export const METER_WARN_FROM = 0.9;

export interface Meter {
  id: string;
  label: string;
  value: number;
  /** `null`: no limit, so the figure stands alone and there is no bar. */
  max: number | null;
}

/** The four limits a pod runs against, each drawn as name, bar and figure. */
export function podMeters(pod: PodBody): Meter[] {
  return [
    {
      id: "connections",
      label: "Connections",
      value: pod.connections.active,
      max: pod.connections.max
    },
    { id: "queries", label: "Queries", value: pod.queries.active, max: pod.queries.max_concurrent },
    {
      id: "threads",
      label: "Execution threads",
      value: pod.execution.in_flight,
      max: pod.execution.threads
    },
    { id: "warm", label: "Warm tenants", value: pod.instances.resident, max: pod.instances.max }
  ];
}

/** How full a meter is, 0 to 1. `null` for a meter with no limit. */
export function meterShare(meter: Meter): number | null {
  if (meter.max === null || meter.max <= 0) return null;
  return Math.min(meter.value / meter.max, 1);
}

export const meterWarns = (meter: Meter): boolean => (meterShare(meter) ?? 0) >= METER_WARN_FROM;

export const meterFigure = (meter: Meter): string =>
  meter.max === null
    ? formatCount(meter.value)
    : `${formatCount(meter.value)} / ${formatCount(meter.max)}`;

export interface Figure {
  id: string;
  label: string;
  value: string;
}

/** The numbers beside the meters, in one line. A figure not measured is a dash. */
export function podFigures(pod: PodBody): Figure[] {
  return [
    { id: "queued", label: "queued", value: formatCount(pod.queries.queued) },
    {
      id: "cache",
      label: "cache hit",
      value: pod.cache.hit_ratio === null ? "—" : formatPercent(pod.cache.hit_ratio)
    },
    { id: "spill", label: "spilled", value: formatBytes(pod.instances.spill_bytes) },
    {
      id: "waited",
      label: "writes waited over 60 s",
      value:
        pod.write_lock.waits_over_60s === null ? "—" : formatCount(pod.write_lock.waits_over_60s)
    },
    {
      id: "failed",
      label: "failed",
      value: `${formatCount(pod.queries.failed + pod.queries.timed_out)} of ${formatCount(pod.queries.total)}`
    }
  ];
}

/**
 * One y maximum for every pod's last-hour bars, so a quiet pod looks quiet beside a
 * busy one instead of each filling its own box.
 */
export function sharedQueryMax(pools: MonitorPool[]): number {
  let tallest = 0;
  for (const pool of pools) {
    for (const entry of pool.pods) {
      for (const point of entry.pod?.series.points ?? [])
        tallest = Math.max(tallest, point.queries);
    }
  }
  return niceMax(tallest, "integer");
}

/** A pod running a build without the API is not down: it is older. */
export const isOlderPod = (error: string): boolean => error.toLowerCase().startsWith("older");
