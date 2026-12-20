import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { InternalJobsService } from "@/services/api/internalJobs";
import queryKeys from "../queryKey";
import { internalJobsErrorCode, internalJobsErrorMessage } from "./errorMessage";

/** Asks a task's run to stop; the toast says whether it was ended at once or told to wind down. */
export const useCancelTask = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (taskId: string) => InternalJobsService.cancelTask(taskId),
    onSuccess: (res) => {
      toast.success(res.closed ? "Run ended" : "Run asked to stop; it winds down in a few seconds");
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
    },
    onError: (error: unknown) => {
      toast.error(
        internalJobsErrorCode(error) === "not_live"
          ? "The task already ended"
          : internalJobsErrorMessage(error, "Stop failed")
      );
    }
  });
};
