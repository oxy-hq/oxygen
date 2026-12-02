import type { QueueRow } from "@/services/api/internalJobs";

/**
 * What the jobs console shows, as pure functions: which rows, how many of each status,
 * and what the list is of.
 *
 * **The console holds the latest N failures, not every job.** It reads
 * `recent-failures?limit=200`, so its "All" tab is "every failed or dead job among the
 * latest 200", and on prod its tabs read "All 200 / Failed 200" while the queue held
 * 1,836 failures. The caption names the window (`listCaption`) and the tab counts follow
 * the search box (`viewCounts`), so neither claims more than the page loaded.
 */

export type Filter = "all" | "failed" | "dead";

/** Free text across everything an operator greps for: ids, tenant, worker, type, error. */
export function matchesQuery(row: QueueRow, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  return [
    row.task_id,
    row.run_id,
    row.task_type,
    row.worker_id,
    row.workspace_name,
    row.org_name,
    row.originating_user_email,
    row.run_error_message
  ].some((field) => field?.toLowerCase().includes(q));
}

export function visibleRows(rows: readonly QueueRow[], filter: Filter, query: string): QueueRow[] {
  return rows.filter(
    (r) => (filter === "all" || r.queue_status === filter) && matchesQuery(r, query)
  );
}

/** Each tab's count among the rows the search matches, so a count is what its tab shows. */
export function viewCounts(rows: readonly QueueRow[], query: string): Record<Filter, number> {
  const matched = rows.filter((r) => matchesQuery(r, query));
  return {
    all: matched.length,
    failed: matched.filter((r) => r.queue_status === "failed").length,
    dead: matched.filter((r) => r.queue_status === "dead").length
  };
}

/**
 * What the list is of. Fewer rows than the limit is everything the queue retains; a
 * full page is the latest `limit`, "of N" once the queue's own count has answered
 * (`retained`: failed + dead rows still in the queue, `null` while unknown).
 */
export function listCaption(loaded: number, limit: number, retained: number | null): string {
  const n = (x: number) => x.toLocaleString("en-US");
  if (loaded < limit) return loaded === 1 ? "1 retained" : `All ${n(loaded)} retained`;
  if (retained === null || retained <= loaded) return `Latest ${n(loaded)}`;
  return `Latest ${n(loaded)} of ${n(retained)} retained`;
}

/** The empty state's line: a search that matched nothing, or a tab with nothing in it. */
export function emptyTitle(filter: Filter, query: string): string {
  const q = query.trim();
  if (q) return `No jobs match "${q}".`;
  return filter === "all" ? "No failed or dead jobs." : `No ${filter} jobs.`;
}

/**
 * The dead jobs "Select all dead" may pick: those among the first `shown` rows, the ones
 * drawn. The list draws a page at a time, and a bulk delete is permanent, so it reaches
 * nothing the operator has not been shown.
 */
export function drawnDeadIds(rows: readonly QueueRow[], shown: number): string[] {
  return rows
    .slice(0, shown)
    .filter((r) => r.queue_status === "dead")
    .map((r) => r.task_id);
}
