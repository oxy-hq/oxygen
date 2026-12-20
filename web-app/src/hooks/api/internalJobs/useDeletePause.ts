import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { InternalJobsService } from "@/services/api/internalJobs";
import queryKeys from "../queryKey";
import { internalJobsErrorMessage } from "./errorMessage";

export const useDeletePause = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => InternalJobsService.deletePause(id),
    onSuccess: () => {
      toast.success("Resumed");
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
    },
    onError: (error: unknown) => toast.error(internalJobsErrorMessage(error, "Resume failed"))
  });
};
