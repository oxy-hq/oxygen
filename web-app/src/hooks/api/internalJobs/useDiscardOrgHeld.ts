import { useMutation, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import { InternalJobsService } from "@/services/api/internalJobs";
import queryKeys from "../queryKey";
import { internalJobsErrorMessage } from "./errorMessage";

/** Drop the queued runs an org's functions kill switch holds. */
export const useDiscardOrgHeld = () => {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (orgId: string) => InternalJobsService.discardOrgHeld(orgId),
    onSuccess: (done) => {
      toast.success(
        done.discarded === 1 ? "Discarded 1 queued run" : `Discarded ${done.discarded} queued runs`
      );
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
    },
    onError: (error: unknown) => toast.error(internalJobsErrorMessage(error, "Discard failed"))
  });
};
