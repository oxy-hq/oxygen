import { useQuery } from "@tanstack/react-query";
import queryKeys from "@/hooks/api/queryKey";
import { getAirhouseStats } from "@/services/api/airhouseStats";

/**
 * What Airhouse reports about itself, read live on each request. Airhouse caches
 * its own reports for a minute, so asking more often returns the same numbers.
 */
export function useAirhouseStats() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminStats(),
    queryFn: getAirhouseStats,
    staleTime: 30_000,
    refetchInterval: 60_000
  });
}
