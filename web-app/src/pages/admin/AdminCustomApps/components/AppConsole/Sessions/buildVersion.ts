import type { AppBuild } from "@/types/apps";
import { releaseLabel } from "../../AppDetail/components/Releases/lanes";

/**
 * Which version of the app a session ran, from the build that served it.
 *
 * A recording carries `window.__OXY_APP__.buildId`, the build row's uuid; a person
 * knows the build by the id it was published as (`pulse-r4-5aef289ebb37`,
 * `storefront-1.2.0`, a commit), which is what Releases and Builds call it. A build
 * gone from the history (pruned) is named by the start of its uuid instead.
 */
export type VersionOf = (buildId: string) => string | null;

export function versionLookup(builds: Pick<AppBuild, "id" | "build_id">[]): VersionOf {
  const byRow = new Map(builds.map((b) => [b.id, releaseLabel(b.build_id)]));
  return (buildId) => (buildId ? (byRow.get(buildId) ?? buildId.slice(0, 8)) : null);
}
