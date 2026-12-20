import type { PendingRemoval, RemovalBacklog } from "@/services/api/airhouseAdmin";
import { formatAge } from "../AdminAirhouseStats/format";

/**
 * The deletion backlog: tenants of deleted workspaces that Airhouse still holds.
 *
 * A sweeper removes each one and then its record, so a row is either waiting its
 * turn or failing, and only `last_error` tells them apart. Kept pure, with the clock
 * passed in, so what the page claims about age is tested rather than screenshotted.
 */

export type RemovalState = "failing" | "waiting";

/** A removal that has failed at least once says why; one that has not is just waiting. */
export function removalState(removal: PendingRemoval): RemovalState {
  return removal.last_error ? "failing" : "waiting";
}

/** Whole seconds since the workspace was deleted, or `null` when the time is unreadable. */
export function waitingSecs(removal: PendingRemoval, now: Date): number | null {
  const since = Date.parse(removal.waiting_since);
  if (Number.isNaN(since)) return null;
  return Math.max(Math.floor((now.getTime() - since) / 1000), 0);
}

/** "2 d", or "unknown" for a time that cannot be read. */
export function waitingLabel(removal: PendingRemoval, now: Date): string {
  const secs = waitingSecs(removal, now);
  return secs === null ? "unknown" : formatAge(secs);
}

export interface BacklogSummary {
  /** Every row waiting, which can exceed the rows sent. */
  total: number;
  failing: number;
  /** The longest wait among the rows sent, in seconds. */
  oldestSecs: number | null;
  /** The server sent fewer rows than wait. */
  partial: boolean;
}

export function summarizeBacklog(backlog: RemovalBacklog, now: Date): BacklogSummary {
  const ages = backlog.rows
    .map((row) => waitingSecs(row, now))
    .filter((secs): secs is number => secs !== null);
  return {
    total: backlog.total,
    failing: backlog.rows.filter((row) => removalState(row) === "failing").length,
    oldestSecs: ages.length === 0 ? null : Math.max(...ages),
    partial: backlog.total > backlog.rows.length
  };
}

/** The line on the page bar, or `null` when nothing waits. */
export function backlogLabel(summary: BacklogSummary): string | null {
  if (summary.total === 0) return null;
  const parts = [`${summary.total} waiting to be deleted`];
  if (summary.failing > 0) parts.push(`${summary.failing} failing`);
  if (summary.oldestSecs !== null) parts.push(`oldest ${formatAge(summary.oldestSecs)}`);
  return parts.join(" · ");
}

/** Whether the backlog deserves the eye: a removal has failed. A short queue alone does not. */
export const backlogNeedsAttention = (summary: BacklogSummary): boolean => summary.failing > 0;
