import type { Statement, WriteLock } from "@/services/api/airhouseMonitor";
import { formatDuration } from "./format";
import { LONG_LOCK_MS } from "./tenantsModel";

export const ACTIVITY_VIEWS = ["running", "slow", "failed", "top"] as const;
export type ActivityView = (typeof ACTIVITY_VIEWS)[number];

export const VIEW_LABEL: Record<ActivityView, string> = {
  running: "Running now",
  slow: "Slow",
  failed: "Failed",
  top: "Most total time"
};

/** The view `?view=` names, or the first one for a value that is not a view. */
export const parseView = (value: string | null): ActivityView =>
  ACTIVITY_VIEWS.find((view) => view === value) ?? "running";

const LITERALS = "Literal values are replaced by ?.";

/** The one line under the view control: what the list holds, and that literals are hidden. */
export function viewNote(view: ActivityView, slowThresholdMs: number | null): string {
  const lead: Record<ActivityView, string> = {
    running: "Statements running now, longest first.",
    slow:
      slowThresholdMs === null
        ? "The 100 slowest statements, last hour. A list of 100 may have more behind it."
        : `The 100 slowest statements that took ${formatDuration(slowThresholdMs)} or longer, last hour. A list of 100 may have more behind it.`,
    failed:
      "The 100 newest statements that failed, timed out or were rejected. A list of 100 may have more behind it.",
    top: "The 100 statements with the most total time, since each pod started. A list of 100 may have more behind it."
  };
  return `${lead[view]} ${LITERALS}`;
}

export const STATE_LABEL: Record<Statement["state"], string> = {
  queued: "queued",
  waiting_write_lock: "waiting for write lock",
  running: "running"
};

/** A write lock someone waits behind, held past the long-lock mark, is the one that is wrong. */
export const lockIsLong = (lock: Pick<WriteLock, "held_ms" | "waiting">): boolean =>
  lock.waiting > 0 && lock.held_ms > LONG_LOCK_MS;

/** Each row's total time as a share of the largest, for the bar in the cell. */
export function shares(totals: number[]): number[] {
  const largest = Math.max(...totals, 0);
  return totals.map((total) => (largest > 0 ? total / largest : 0));
}

/** A time in milliseconds, or the dash for one that was not measured. */
export const optionalDuration = (ms: number | null): string =>
  ms === null ? "—" : formatDuration(ms);
