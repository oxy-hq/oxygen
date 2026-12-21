/**
 * What a finished statement cost, and how far a running one is, as the activity tables
 * show them.
 *
 * Pure: no React, no clock. Every figure is optional on the wire and **absent is not
 * zero**: an engine without the figures sends none, and a statement that never ran has
 * none. So an absent figure is a dash, a measured zero is "0 B" or "0 ms", and a value
 * that cannot be a figure (negative, not finite, over 100 for a percentage) is absent
 * here too, whatever the server let through.
 */
import type { Query, QueryCost } from "@/services/api/airhouseMonitor";
import { formatBytes, formatDuration } from "./format";

export const DASH = "—";

const count = new Intl.NumberFormat("en-US");

const isFigure = (v: number | null | undefined): v is number =>
  typeof v === "number" && Number.isFinite(v) && v >= 0;

/** `702.9 KiB`, or a dash when the figure is absent. */
export const dataRead = (bytes: number | null | undefined): string =>
  isFigure(bytes) ? formatBytes(bytes) : DASH;

/** `10 ms`, `8.3 s`, or a dash. CPU time is summed over threads, so it can exceed the elapsed time. */
export const cpuTime = (seconds: number | null | undefined): string =>
  isFigure(seconds) ? formatDuration(seconds * 1000) : DASH;

/** `42%`, or `null` for a figure that is absent or outside 0 to 100: show nothing, never `0%`. */
export function progress(percent: number | null | undefined): string | null {
  if (typeof percent !== "number" || !Number.isFinite(percent)) return null;
  if (percent < 0 || percent > 100) return null;
  return `${Math.round(percent)}%`;
}

export interface CostDetail {
  /** Keys the test id. */
  key: "read_requests" | "rows_scanned" | "peak_memory" | "spilled";
  label: string;
  value: string;
}

/**
 * The figures that do not earn a column, each present only when the engine sent it.
 * Data read and CPU time are the two a person triages cost with; these are the rest.
 */
export function costDetails(row: QueryCost): CostDetail[] {
  const out: CostDetail[] = [];
  if (isFigure(row.read_requests))
    out.push({
      key: "read_requests",
      label: "Storage requests",
      value: count.format(row.read_requests)
    });
  if (isFigure(row.rows_scanned))
    out.push({ key: "rows_scanned", label: "Rows scanned", value: count.format(row.rows_scanned) });
  if (isFigure(row.peak_memory_bytes))
    out.push({
      key: "peak_memory",
      label: "Peak memory",
      value: formatBytes(row.peak_memory_bytes)
    });
  if (isFigure(row.peak_temp_bytes))
    out.push({ key: "spilled", label: "Spilled to disk", value: formatBytes(row.peak_temp_bytes) });
  return out;
}

/** Whether the engine sent any figure at all for this statement. */
export const hasCost = (row: QueryCost): boolean =>
  isFigure(row.bytes_read) ||
  isFigure(row.cpu_seconds) ||
  isFigure(row.bytes_written) ||
  costDetails(row).length > 0 ||
  row.from_cache === true;

/**
 * Whether the two cost columns are shown. Only when some row in the list has a figure, so
 * a list read from an engine that sends none is the table it always was, with no column
 * of dashes added.
 */
export const showCostColumns = (rows: Pick<Query, keyof QueryCost>[]): boolean =>
  rows.some(hasCost);
