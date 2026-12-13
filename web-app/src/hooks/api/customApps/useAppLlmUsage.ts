import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CustomAppsService } from "@/services/api/customApps";
import queryKeys from "../queryKey";

/** The app's model calls over the last `days`: counts, never content. */
export function useAppLlmUsage(appId: string | undefined, days = 30) {
  return useQuery({
    queryKey: queryKeys.customApps.llmUsage(appId ?? "", days),
    queryFn: () => CustomAppsService.getLlmUsage(appId as string, days),
    enabled: !!appId
  });
}

/** Pause or allow the app's model calls, then re-read its usage. The caller
 *  shows a failure; the switch stays where the server last said it was. */
export function useSetAppLlmAccess(appId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (paused: boolean) => CustomAppsService.setLlmAccess(appId, paused),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["customApps", "llmUsage", appId] })
  });
}
