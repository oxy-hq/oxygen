import { useQuery } from "@tanstack/react-query";
import { InternalJobsService } from "@/services/api/internalJobs";
import { internalJobsTaskKeys } from "./internalJobsKeys";

const DEFAULT_INTERVAL_MS = 10_000;

/** The queue lanes with their load and limits, every lane always present. */
export const useLanes = (options: { paused?: boolean } = {}) =>
  useQuery({
    queryKey: internalJobsTaskKeys.lanes(),
    queryFn: () => InternalJobsService.lanes(),
    refetchInterval: options.paused ? false : DEFAULT_INTERVAL_MS,
    retry: false
  });
