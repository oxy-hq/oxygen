import type { FunctionFailureGroup, FunctionFailureSummary } from "@/types/appPauses";
import { consolePagePath } from "../../AppConsole/consolePages";

/**
 * The pure half of the fleet's "Failing functions" panel: the window, the order of the
 * rows, what narrowing to one org does to the numbers, the line that leads with them, and
 * where a row goes.
 */

export const FAILURE_WINDOWS = {
  "24h": { label: "24 hours", ms: 24 * 3_600_000 },
  "7d": { label: "7 days", ms: 7 * 24 * 3_600_000 }
} as const;
export type FailureWindow = keyof typeof FAILURE_WINDOWS;

/** The most groups the server returns: past it `truncated` is true. */
export const MAX_GROUPS = 200;

/** A window ending at `anchor`: the pair the server reads as `since` and `until`. */
export function failureRange(
  window: FailureWindow,
  anchor: number
): { since: string; until: string } {
  return {
    since: new Date(anchor - FAILURE_WINDOWS[window].ms).toISOString(),
    until: new Date(anchor).toISOString()
  };
}

/**
 * Worst first: most failures, then the one that failed most recently, then a total order
 * so two groups never swap between reads. The server sorts the same way; sorting again here
 * keeps the order true of a response that did not (an older build, a cache).
 */
export function orderGroups(groups: readonly FunctionFailureGroup[]): FunctionFailureGroup[] {
  return [...groups].sort(
    (a, b) =>
      b.failures - a.failures ||
      Date.parse(b.last_failed_at) - Date.parse(a.last_failed_at) ||
      (a.org_slug ?? "").localeCompare(b.org_slug ?? "") ||
      a.app_slug.localeCompare(b.app_slug) ||
      a.function_name.localeCompare(b.function_name)
  );
}

/** The ordered rows, narrowed to one org when the fleet is. The server narrows by `org_id` when
 *  it can; narrowing by slug again is what keeps a row of another org off an org's screen. */
export function visibleGroups(
  summary: FunctionFailureSummary,
  orgSlug: string | null
): FunctionFailureGroup[] {
  const ordered = orderGroups(summary.groups);
  return orgSlug ? ordered.filter((g) => g.org_slug === orgSlug) : ordered;
}

export interface Headline {
  failures: number;
  functions: number;
  apps: number;
  /** More groups existed than came back: the function and app counts are lower bounds. */
  atLeast: boolean;
}

/**
 * The numbers the panel leads with. `total_failures` counts every failure in the scope the
 * server was asked for, so it is the answer when the server was asked for this org (or for
 * the whole fleet). When the fleet is narrowed to an org the server was not told about, the
 * total would count other orgs' failures, so it is the sum of the rows shown instead.
 */
export function headline(
  summary: FunctionFailureSummary,
  orgSlug: string | null,
  serverNarrowed: boolean
): Headline {
  const groups = visibleGroups(summary, orgSlug);
  const sum = groups.reduce((n, g) => n + g.failures, 0);
  return {
    failures: orgSlug && !serverNarrowed ? sum : summary.total_failures,
    functions: groups.length,
    apps: new Set(groups.map((g) => g.app_id)).size,
    atLeast: summary.truncated
  };
}

/** "57" and "failures in 3 functions across 2 apps": the number is drawn larger. */
export function headlineParts(h: Headline): { value: string; rest: string } {
  const fns = `${h.atLeast ? "at least " : ""}${h.functions} ${h.functions === 1 ? "function" : "functions"}`;
  const apps = `${h.apps} ${h.apps === 1 ? "app" : "apps"}`;
  return {
    value: h.failures.toLocaleString("en-US"),
    rest: `${h.failures === 1 ? "failure" : "failures"} in ${fns} across ${apps}`
  };
}

/** The empty panel's one line. */
export const emptySentence = (window: FailureWindow): string =>
  `No function failed in production in the last ${FAILURE_WINDOWS[window].label.toLowerCase()}.`;

/** Where a row goes: that app's Functions page with the function open. Null when the org's
 *  slug is unknown, since the console's address needs it. */
export function failureHref(
  group: Pick<FunctionFailureGroup, "org_slug" | "app_slug" | "function_name">
): string | null {
  if (!group.org_slug) return null;
  return consolePagePath({ org_slug: group.org_slug, slug: group.app_slug }, "functions", "", {
    fn: group.function_name
  });
}

/** Which pause holds the function, if any: the whole app's first, since it holds every function. */
export function pausedBy(
  group: Pick<FunctionFailureGroup, "functions_paused" | "function_paused">
): "app" | "function" | null {
  if (group.functions_paused) return "app";
  return group.function_paused ? "function" : null;
}

/** A stable key for a row: one function of one app. */
export const groupKey = (g: Pick<FunctionFailureGroup, "app_id" | "function_name">): string =>
  `${g.app_id}:${g.function_name}`;
