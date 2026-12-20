import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { InternalJobsService } from "@/services/api/internalJobs";
import queryKeys from "../queryKey";

export type BulkTaskKind = "reenqueue" | "delete" | "stop";

const OPS: Record<BulkTaskKind, (taskId: string) => Promise<unknown>> = {
  reenqueue: (id) => InternalJobsService.reenqueueDead(id),
  delete: (id) => InternalJobsService.deleteDead(id),
  stop: (id) => InternalJobsService.cancelTask(id)
};

const PAST: Record<BulkTaskKind, string> = {
  reenqueue: "Re-enqueued",
  delete: "Deleted",
  stop: "Asked to stop"
};

const VERB: Record<BulkTaskKind, string> = {
  reenqueue: "re-enqueue",
  delete: "delete",
  stop: "stop"
};

/**
 * One action over many tasks. Calls the service directly so the per-task toast of the
 * single hooks does not fire N times: one summary toast, one invalidation.
 */
export const useBulkTaskAction = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: async ({ kind, ids }: { kind: BulkTaskKind; ids: string[] }) => {
      const results = await Promise.allSettled(ids.map((id) => OPS[kind](id)));
      const ok = results.filter((r) => r.status === "fulfilled").length;
      return { kind, ok, failed: results.length - ok };
    },
    onSuccess: ({ kind, ok, failed }) => {
      if (ok > 0 && failed === 0) toast.success(`${PAST[kind]} ${ok} task${ok === 1 ? "" : "s"}`);
      else if (ok > 0) toast.success(`${PAST[kind]} ${ok} / ${ok + failed} (${failed} failed)`);
      else toast.error(`Failed to ${VERB[kind]} ${failed}`);
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
    },
    onError: () => toast.error("The bulk action failed")
  });
};
