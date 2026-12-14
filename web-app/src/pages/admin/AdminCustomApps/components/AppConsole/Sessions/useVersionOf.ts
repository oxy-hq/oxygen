import { useMemo } from "react";
import { useAppBuilds } from "@/hooks/api/customApps/useAppBuilds";
import { type VersionOf, versionLookup } from "./buildVersion";

/** The version lookup over the app's build history: the read the console already polls. */
export function useVersionOf(appId: string): VersionOf {
  const builds = useAppBuilds(appId);
  return useMemo(() => versionLookup(builds.data?.builds ?? []), [builds.data]);
}
