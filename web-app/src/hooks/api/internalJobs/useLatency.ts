import { useQuery } from "@tanstack/react-query";
import { InternalJobsService } from "@/services/api/internalJobs";
import { internalJobsTaskKeys } from "./internalJobsKeys";

const DEFAULT_INTERVAL_MS = 15_000;

/** Waiting and run times per kind of work over the last `hours` (1..168). */
export const useLatency = (hours: number, options: { paused?: boolean } = {}) =>
  useQuery({
    queryKey: internalJobsTaskKeys.latency(hours),
    queryFn: () => InternalJobsService.latency(hours),
    refetchInterval: options.paused ? false : DEFAULT_INTERVAL_MS
  });
