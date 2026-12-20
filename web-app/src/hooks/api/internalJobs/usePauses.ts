import { useQuery } from "@tanstack/react-query";
import { InternalJobsService } from "@/services/api/internalJobs";
import { internalJobsTaskKeys } from "./internalJobsKeys";

const DEFAULT_INTERVAL_MS = 10_000;

/**
 * The active queue pauses. Platform-wide staff only: a bounded grant gets 404, which is
 * not retried (the page hides the control on it).
 */
export const usePauses = (options: { paused?: boolean } = {}) =>
  useQuery({
    queryKey: internalJobsTaskKeys.pauses(),
    queryFn: () => InternalJobsService.pauses(),
    refetchInterval: options.paused ? false : DEFAULT_INTERVAL_MS,
    retry: false
  });
