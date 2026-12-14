import { useQuery } from "@tanstack/react-query";
import { AppHeatmapsService, type HeatmapQuery } from "@/services/api/appHeatmaps";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/**
 * The screens people clicked on, busiest first. `retry: false` as for the recordings:
 * a 501 (no observability store) is a state to render.
 */
export const useHeatmapScreens = (orgSlug: string, appSlug: string, query: HeatmapQuery) =>
  useQuery({
    queryKey: sessionInsightsKeys.heatmapScreens(orgSlug, appSlug, query),
    queryFn: () => AppHeatmapsService.screens(orgSlug, appSlug, query),
    enabled: !!orgSlug && !!appSlug,
    staleTime: 30_000,
    retry: false
  });

/** One screen's click grid, top elements, scroll reach and a recording to draw it from. */
export const useHeatmap = (
  orgSlug: string,
  appSlug: string,
  path: string | null,
  query: HeatmapQuery
) =>
  useQuery({
    queryKey: sessionInsightsKeys.heatmap(orgSlug, appSlug, path ?? "", query),
    queryFn: () => AppHeatmapsService.heatmap(orgSlug, appSlug, path as string, query),
    enabled: !!orgSlug && !!appSlug && !!path,
    staleTime: 30_000,
    retry: false
  });
