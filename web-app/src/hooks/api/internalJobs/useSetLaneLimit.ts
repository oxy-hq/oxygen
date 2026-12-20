import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { InternalJobsService, type SetLaneLimitBody } from "@/services/api/internalJobs";
import { internalJobsErrorMessage } from "./errorMessage";
import { internalJobsTaskKeys } from "./internalJobsKeys";

export const useSetLaneLimit = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: ({ lane, body }: { lane: string; body: SetLaneLimitBody }) =>
      InternalJobsService.setLaneLimit(lane, body),
    onSuccess: () => {
      toast.success("Limit saved");
      qc.invalidateQueries({ queryKey: internalJobsTaskKeys.lanes() });
    },
    onError: (error: unknown) => toast.error(internalJobsErrorMessage(error, "Limit not saved"))
  });
};
