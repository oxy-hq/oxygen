import type { KindLatency } from "@/services/api/internalJobs";
import { formatDurationMs } from "../JobsConsole/tasksModel";

/**
 * The work-by-kind table's order: the kind whose oldest claimable task has waited longest
 * first (a kind with nothing waiting last), then the one with most tasks waiting, then
 * by name so the order never wobbles between polls.
 */
export function sortKinds(kinds: readonly KindLatency[]): KindLatency[] {
  return [...kinds].sort((a, b) => {
    const oldest = (b.oldest_queued_secs ?? -1) - (a.oldest_queued_secs ?? -1);
    if (oldest !== 0) return oldest;
    if (b.queued !== a.queued) return b.queued - a.queued;
    return a.kind.localeCompare(b.kind);
  });
}

/** A percentile in words; `null` is "not measured" (no claim in the window), a dash. */
export const percentileLabel = (ms: number | null): string =>
  ms === null ? "—" : formatDurationMs(ms);
