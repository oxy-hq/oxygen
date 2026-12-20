import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { type CreatePauseBody, InternalJobsService } from "@/services/api/internalJobs";
import queryKeys from "../queryKey";
import { internalJobsErrorCode, internalJobsErrorMessage } from "./errorMessage";

export const useCreatePause = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (body: CreatePauseBody) => InternalJobsService.createPause(body),
    onSuccess: () => {
      toast.success("Paused");
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
    },
    onError: (error: unknown) => {
      toast.error(
        internalJobsErrorCode(error) === "already_paused"
          ? "That is already paused"
          : internalJobsErrorMessage(error, "Pause failed")
      );
    }
  });
};
