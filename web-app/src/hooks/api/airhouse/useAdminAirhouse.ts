import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isAxiosError } from "axios";
import queryKeys from "@/hooks/api/queryKey";
import type { LimitValues } from "@/pages/admin/AdminAirhouse/limitsModel";
import type { MaintenanceChange } from "@/pages/admin/AdminAirhouse/maintenanceModel";
import {
  type CancelStatementRequest,
  cancelAirhouseStatement,
  getAirhouseDiagnosis,
  getAirhouseLimits,
  getAirhouseMaintenance,
  listAirhouseFleet,
  provisionAirhouseTenant,
  rotateAirhouseServiceAccount,
  runAirhouseMaintenance,
  setAirhouseLimits,
  setAirhouseMaintenance,
  startAirhouseDiagnosis,
  stopAirhouseDiagnosis
} from "@/services/api/airhouseAdmin";

const fleetKey = queryKeys.airhouse.adminFleet;

/**
 * The server's own reason for a failure, or `fallback`.
 *
 * Exported because the provision dialog owns the toast now — one extraction,
 * so the message an operator reads cannot depend on which caller reported it.
 */
export function airhouseErrorMessage(err: unknown, fallback: string): string {
  // The provision handler returns its reason as a plain body — a name
  // collision or "Airhouse is not configured on this deployment" is exactly
  // what an operator needs to read, so surface it rather than a generic error.
  if (isAxiosError(err)) {
    const data = err.response?.data;
    if (typeof data === "string" && data) return data;
    return data?.message ?? err.message;
  }
  return err instanceof Error ? err.message : fallback;
}

/** Every workspace, with its Airhouse tenant when it has one. */
/** `enabled: false` for a caller whose grant cannot reach the route (the console home). */
export function useAirhouseFleet({ enabled = true }: { enabled?: boolean } = {}) {
  return useQuery({
    enabled,
    queryKey: fleetKey(),
    queryFn: listAirhouseFleet,
    // Provisioning is slow and rare; nothing else mutates this behind our back.
    staleTime: 30_000
  });
}

export function useProvisionAirhouseTenant(workspaceId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => provisionAirhouseTenant(workspaceId),
    // Cache invalidation only. The caller owns the toast: this hook is driven
    // through `mutateAsync` in `ProvisionConfirmDialog`, which needs the
    // awaited result to close on success and already reports both outcomes —
    // toasting here too stacked two notifications on one click, and the pair
    // disagreed (this one names the derived tenant id, the dialog names the
    // workspace the operator actually clicked).
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: fleetKey() });
    }
  });
}

/** Replace a workspace's service account. The caller owns the toast, as with provisioning. */
export function useRotateAirhouseServiceAccount(workspaceId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: () => rotateAirhouseServiceAccount(workspaceId),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: fleetKey() });
    }
  });
}

/**
 * Cancel one running statement. The caller owns the toast. The Activity list is
 * read again on success, so the row is gone (or shows what it became) at once.
 */
export function useCancelAirhouseStatement(queryId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (request: CancelStatementRequest) => cancelAirhouseStatement(queryId, request),
    onSuccess: () => {
      void qc.invalidateQueries({ queryKey: queryKeys.airhouse.adminMonitor("activity") });
    }
  });
}

/**
 * A workspace's tenant limits. No retry: an Airhouse with no limits route answers the same
 * way every time, and the panel says so at once rather than after three tries.
 */
export function useAirhouseLimits(workspaceId: string, { enabled = true } = {}) {
  return useQuery({
    enabled,
    queryKey: queryKeys.airhouse.adminLimits(workspaceId),
    queryFn: () => getAirhouseLimits(workspaceId),
    retry: false,
    staleTime: 15_000
  });
}

/**
 * Replace a workspace's override (all `null` clears it). The panel shows the engine's
 * answer at once and reads it again; the caller owns the toast.
 */
export function useSetAirhouseLimits(workspaceId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (limits: LimitValues) => setAirhouseLimits(workspaceId, limits),
    onSuccess: (limits) => {
      qc.setQueryData(queryKeys.airhouse.adminLimits(workspaceId), limits);
      void qc.invalidateQueries({ queryKey: queryKeys.airhouse.adminLimits(workspaceId) });
    }
  });
}

/**
 * Whether the workspace's tenant has diagnosis logs on, on each pod. No retry (an answer
 * is a state, and a failure is one that will fail the same way). While the switch is on
 * the read repeats, so the time left stays true and the panel turns itself off at `until`.
 */
export function useAirhouseDiagnosis(workspaceId: string, { enabled = true } = {}) {
  return useQuery({
    enabled,
    queryKey: queryKeys.airhouse.adminDiagnosis(workspaceId),
    queryFn: () => getAirhouseDiagnosis(workspaceId),
    retry: false,
    staleTime: 10_000,
    refetchInterval: (query) => (query.state.data?.state === "on" ? 15_000 : false)
  });
}

/** Switch diagnosis on (with minutes) or off. The panel shows the engine's answer at once. */
export function useSetAirhouseDiagnosis(workspaceId: string) {
  const qc = useQueryClient();
  return useMutation({
    mutationFn: (change: { on: true; minutes?: number } | { on: false }) =>
      change.on
        ? startAirhouseDiagnosis(workspaceId, change.minutes)
        : stopAirhouseDiagnosis(workspaceId),
    onSuccess: (diagnosis) => {
      qc.setQueryData(queryKeys.airhouse.adminDiagnosis(workspaceId), diagnosis);
      void qc.invalidateQueries({ queryKey: queryKeys.airhouse.adminDiagnosis(workspaceId) });
    }
  });
}

/**
 * Whether the workspace's tenant maintenance is paused. No retry: an Airhouse build with
 * no such route answers the same way every time.
 */
export function useAirhouseMaintenance(workspaceId: string) {
  return useQuery({
    queryKey: queryKeys.airhouse.adminMaintenance(workspaceId),
    queryFn: () => getAirhouseMaintenance(workspaceId),
    retry: false,
    staleTime: 15_000
  });
}

/**
 * Pause, resume or ask to run first. The panel shows the engine's answer at once; a
 * refusal reads the state again, since it means the panel was behind (paused meanwhile).
 */
export function useChangeAirhouseMaintenance(workspaceId: string) {
  const qc = useQueryClient();
  const queryKey = queryKeys.airhouse.adminMaintenance(workspaceId);
  return useMutation({
    mutationFn: (change: MaintenanceChange | "run") =>
      change === "run"
        ? runAirhouseMaintenance(workspaceId)
        : setAirhouseMaintenance(workspaceId, change),
    onSuccess: (state) => qc.setQueryData(queryKey, state),
    onSettled: () => void qc.invalidateQueries({ queryKey })
  });
}

/** The HTTP status of a failed request, when it had one. */
export function airhouseErrorStatus(err: unknown): number | undefined {
  return isAxiosError(err) ? err.response?.status : undefined;
}
