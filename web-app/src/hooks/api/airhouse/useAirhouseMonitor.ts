import { useQuery } from "@tanstack/react-query";
import queryKeys from "@/hooks/api/queryKey";
import {
  getMonitorActivity,
  getMonitorMaintenance,
  getMonitorOverview,
  getMonitorPods,
  getMonitorTenant,
  getMonitorTenants,
  type MonitorOverview
} from "@/services/api/airhouseMonitor";

/**
 * The Airhouse monitoring console's reads. The server reads Airhouse live on each
 * request and stores nothing, so each page polls at the pace its numbers change:
 * the activity page every 10 seconds, the fleet pages every 30 to 60.
 */
const SECOND = 1000;

/**
 * How often the overview is read again. Not at all for an Airhouse without the
 * monitoring API: the earlier report shown in its place polls for itself, and this
 * answer changes only when Airhouse is upgraded.
 */
export const overviewRefetchMs = (api: MonitorOverview["api"] | undefined): number | false =>
  api === "legacy" ? false : 30 * SECOND;

/** The overview. The page frame reads it too (navigation counts, the legacy fallback). */
export function useMonitorOverview() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitor("overview"),
    queryFn: getMonitorOverview,
    staleTime: 15 * SECOND,
    refetchInterval: (query) => overviewRefetchMs(query.state.data?.api)
  });
}

export function useMonitorTenants() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitor("tenants"),
    queryFn: getMonitorTenants,
    staleTime: 30 * SECOND,
    refetchInterval: 60 * SECOND
  });
}

export function useMonitorTenant(tenantId: string) {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitorTenant(tenantId),
    queryFn: () => getMonitorTenant(tenantId),
    staleTime: 15 * SECOND,
    refetchInterval: 30 * SECOND
  });
}

export function useMonitorActivity() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitor("activity"),
    queryFn: getMonitorActivity,
    staleTime: 5 * SECOND,
    refetchInterval: 10 * SECOND
  });
}

export function useMonitorPods() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitor("pods"),
    queryFn: getMonitorPods,
    staleTime: 15 * SECOND,
    refetchInterval: 30 * SECOND
  });
}

export function useMonitorMaintenance() {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMonitor("maintenance"),
    queryFn: getMonitorMaintenance,
    staleTime: 30 * SECOND,
    refetchInterval: 60 * SECOND
  });
}
