import { useMemo } from "react";
import { INTERNAL_JOBS_PATHS, type TaskRow, type TasksParams } from "@/services/api/internalJobs";
import { useAdminList } from "../adminList/useAdminList";
import { internalJobsTaskKeys } from "./internalJobsKeys";

const DEFAULT_INTERVAL_MS = 10_000;

/**
 * Rows with each `task_id` once, the first occurrence winning. Pages fetched at different
 * moments can both hold a task that moved between them; one row per id keeps React keys unique.
 */
export function dedupeByTaskId<T extends { task_id: string }>(rows: readonly T[]): T[] {
  const seen = new Set<string>();
  return rows.filter((row) => {
    if (seen.has(row.task_id)) return false;
    seen.add(row.task_id);
    return true;
  });
}

/**
 * The tasks of one view (live: newest created first; finished: most recently finished
 * first), a page at a time through the server's `Link`. Polls with the page like the
 * other readings (a poll refetches the loaded pages).
 */
export const useTasks = (
  params: TasksParams,
  options: { paused?: boolean; intervalMs?: number } = {}
) => {
  const { paused = false, intervalMs = DEFAULT_INTERVAL_MS } = options;
  const list = useAdminList<TaskRow>({
    queryKey: internalJobsTaskKeys.tasks(),
    path: INTERNAL_JOBS_PATHS.tasks,
    params: { ...params, limit: 50 },
    refetchInterval: paused ? false : intervalMs
  });
  const items = useMemo(() => dedupeByTaskId(list.items), [list.items]);
  return { ...list, items };
};
