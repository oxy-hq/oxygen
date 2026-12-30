import { useQuery } from "@tanstack/react-query";
import { AppBuildManifestService } from "@/services/api/appBuildManifest";
import type { CustomApp } from "@/types/apps";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/**
 * The app's production `oxy-app.json`, as JSON. Never an error: when the file cannot be
 * read (refused, missing, timed out) this settles to `null`, and a caller goes without
 * what the app declares. The Feedback page reads its survey definitions from it.
 */
export const useAppBuildManifest = (app: Pick<CustomApp, "id" | "url">) =>
  useQuery({
    queryKey: sessionInsightsKeys.buildManifest(app.id, app.url),
    queryFn: () => AppBuildManifestService.read(app.url).catch(() => null),
    enabled: !!app.url,
    retry: false,
    staleTime: 5 * 60_000
  });
