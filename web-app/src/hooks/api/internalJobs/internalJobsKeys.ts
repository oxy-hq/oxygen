/**
 * Keys of the internal-jobs hooks added after `queryKey.ts` hit its size limit. They keep
 * the `["admin", "internal-jobs", …]` prefix, so `queryKeys.internalJobs.all` invalidates
 * them with the rest.
 */
const ALL = ["admin", "internal-jobs"] as const;

export const internalJobsTaskKeys = {
  /** The paged all-tasks list; `useAdminList` appends the filters. */
  tasks: () => [...ALL, "tasks"] as const,
  taskDetail: (taskId: string) => [...ALL, "task", taskId] as const,
  pauses: () => [...ALL, "pauses"] as const,
  lanes: () => [...ALL, "lanes"] as const,
  latency: (hours: number) => [...ALL, "latency", hours] as const
};
