import type { CustomApp } from "@/types/apps";
import { type HealthIndex, needsAttention, statusOf } from "./appStatus";

export interface FleetSection {
  id: string;
  title: string | null;
  apps: CustomApp[];
}

/**
 * The rows, split into what wants a person and everything else — the split the table
 * leads with, so the first thing an operator reads is either the short list of apps to
 * look at, or nothing at all. The order inside each is `byAttention`'s, unchanged.
 *
 * No headings when there is nothing to split: a table where every app is fine (or every
 * app needs a look) would only gain a heading that restates the filter.
 */
export function fleetSections(
  rows: readonly CustomApp[],
  health: HealthIndex | undefined
): FleetSection[] {
  const attention = rows.filter((a) => needsAttention(statusOf(a, health)));
  if (attention.length === 0 || attention.length === rows.length) {
    return [{ id: "all", title: null, apps: [...rows] }];
  }
  const rest = rows.filter((a) => !needsAttention(statusOf(a, health)));
  return [
    { id: "attention", title: "Needs a look", apps: attention },
    { id: "rest", title: "Everything else", apps: rest }
  ];
}
