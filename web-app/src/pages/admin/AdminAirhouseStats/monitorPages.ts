import {
  BroomIcon,
  CubeIcon,
  HardDrivesIcon,
  type Icon as PhosphorIcon,
  PulseIcon,
  SquaresFourIcon
} from "@phosphor-icons/react";
import ROUTES from "@/libs/utils/routes";
import type { Finding } from "@/services/api/airhouseMonitor";

/**
 * The pages of the Airhouse monitoring console, each at its own address under
 * `/admin/airhouse/stats`. A page's state (`?view=`, `?q=`, `?sort=`, `?tenant=`) is
 * its own: moving to another page drops it, so a link never carries a selection into
 * a page that cannot show it.
 */
export type MonitorPageId = "overview" | "tenants" | "activity" | "pods" | "maintenance";

export interface MonitorPage {
  id: MonitorPageId;
  label: string;
  to: string;
  icon: PhosphorIcon;
}

export const MONITOR_PAGES: readonly MonitorPage[] = [
  { id: "overview", label: "Overview", to: ROUTES.ADMIN.AIRHOUSE_STATS, icon: SquaresFourIcon },
  { id: "tenants", label: "Tenants", to: ROUTES.ADMIN.AIRHOUSE_STATS_TENANTS, icon: CubeIcon },
  { id: "activity", label: "Activity", to: ROUTES.ADMIN.AIRHOUSE_STATS_ACTIVITY, icon: PulseIcon },
  { id: "pods", label: "Data planes", to: ROUTES.ADMIN.AIRHOUSE_STATS_PODS, icon: HardDrivesIcon },
  {
    id: "maintenance",
    label: "Maintenance",
    to: ROUTES.ADMIN.AIRHOUSE_STATS_MAINTENANCE,
    icon: BroomIcon
  }
];

/** The page a pathname is on. A tenant's page counts as Tenants. */
export function monitorPageAt(pathname: string): MonitorPageId {
  const clean = pathname.replace(/\/+$/, "");
  const hit = MONITOR_PAGES.filter((p) => p.id !== "overview").find(
    (p) => clean === p.to || clean.startsWith(`${p.to}/`)
  );
  return hit?.id ?? "overview";
}

/** Whether `pathname` is the overview, which is the bare console address. */
export const isOverviewPath = (pathname: string): boolean =>
  pathname.replace(/\/+$/, "") === ROUTES.ADMIN.AIRHOUSE_STATS;

/** Where a finding points: its tenant's page, or the page its kind belongs to. */
export function findingPath(target: Finding["target"]): string {
  switch (target.page) {
    case "tenant":
      return target.tenant_id
        ? ROUTES.ADMIN.AIRHOUSE_STATS_TENANT(target.tenant_id)
        : ROUTES.ADMIN.AIRHOUSE_STATS_TENANTS;
    case "activity":
      return ROUTES.ADMIN.AIRHOUSE_STATS_ACTIVITY;
    case "pods":
      return ROUTES.ADMIN.AIRHOUSE_STATS_PODS;
    case "maintenance":
      return target.tenant_id
        ? `${ROUTES.ADMIN.AIRHOUSE_STATS_MAINTENANCE}?tenant=${encodeURIComponent(target.tenant_id)}`
        : ROUTES.ADMIN.AIRHOUSE_STATS_MAINTENANCE;
  }
}

/** The page a finding is counted against in the nav. */
export const findingPage = (target: Finding["target"]): MonitorPageId =>
  target.page === "tenant" ? "tenants" : target.page;
