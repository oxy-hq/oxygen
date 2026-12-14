import { useState } from "react";
import { useHeatmap, useHeatmapScreens } from "@/hooks/api/customApps/useAppHeatmaps";
import { isReplayStoreMissing } from "@/hooks/api/customApps/useAppReplays";
import type { HeatmapDevice } from "@/services/api/appHeatmaps";
import type { CustomApp } from "@/types/apps";
import { type ReplayWindow, WINDOWS } from "../windows";

/**
 * What the Heatmaps tab shows: the device band and window picked, the screens clicked
 * on in them, the screen drawn and its heatmap.
 */
export function useHeatmapsView(app: Pick<CustomApp, "org_slug" | "slug">, environment: string) {
  const [device, setDevice] = useState<HeatmapDevice>("any");
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[1]);
  const [picked, setPicked] = useState<string | null>(null);
  const query = { device, hours: range.value, environment };
  const screens = useHeatmapScreens(app.org_slug, app.slug, query);
  // The busiest screen until one is picked, and again when the picked one has no clicks
  // in this window or band.
  const path =
    screens.data?.find((s) => s.path === picked)?.path ?? screens.data?.[0]?.path ?? null;
  const heatmap = useHeatmap(app.org_slug, app.slug, path, query);
  return {
    device,
    setDevice,
    range,
    setRange,
    setPicked,
    screens,
    path,
    heatmap,
    storeMissing: isReplayStoreMissing(screens.error)
  };
}
