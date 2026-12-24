import type { Diagnosis } from "@/pages/admin/AdminAirhouse/diagnosisModel";
import type { LimitValues, TenantLimits } from "@/pages/admin/AdminAirhouse/limitsModel";
import type {
  MaintenanceChange,
  TenantMaintenance
} from "@/pages/admin/AdminAirhouse/maintenanceModel";
import { apiClient } from "./axios";

/** One workspace on the Airhouse fleet list, with its tenant if it has one. */
export interface AirhouseFleetRow {
  workspace_id: string;
  workspace_name: string;
  org_id: string | null;
  org_name: string;
  /** `none` when the workspace has no tenant yet. */
  status: string;
  tenant_id: string;
  bucket: string;
  prefix: string;
  /**
   * Whether a service account is bound AND its bearer is sealed. Without both,
   * the workspace cannot mint the ephemeral credentials every query uses — it
   * is provisioned in name only, which is invisible until someone runs a query.
   */
  service_account_ready: boolean;
  sa_rotated_at: string | null;

  // Everything below is what an operator would otherwise open psql for. It was
  // always on the row the fleet query loads; the API just dropped it.
  /**
   * When the tenant was provisioned. Pairs with `sa_created_at` to make "never
   * rotated" mean something — alone that phrase reads identically for a tenant
   * provisioned this morning and one provisioned two years ago, and only the
   * second is a finding.
   */
  created_at: string | null;
  /** The service account's Airhouse-side id, for the Airhouse admin API. */
  service_account_id: string | null;
  /** When the service account was bound. */
  sa_created_at: string | null;
  /**
   * The service account's **ceilings**, not the credential a caller gets. Both
   * are written once at provisioning and never varied, so every row reads the
   * same values; the effective role and TTL are chosen per mint by the broker
   * from the caller's org role. A row that deviates from the constants is the
   * finding.
   */
  bearer_max_role: string | null;
  /** The longest a minted credential may live, in seconds. */
  bearer_max_ttl_secs: number | null;
}

/** A tenant of a deleted workspace that Airhouse still holds, waiting to be removed. */
export interface PendingRemoval {
  tenant_id: string;
  /** The deleted workspace. It has no row any more, so no name and no org. */
  workspace_id: string;
  has_service_account: boolean;
  /** When the workspace was deleted. */
  waiting_since: string;
  /** Removals tried so far. A row being removed now already counts its try. */
  attempts: number;
  /** When the sweeper next takes it. In the past, it is due. */
  next_attempt_at: string;
  /** Why the last try failed. */
  last_error: string | null;
}

/** The oldest waiting removals, and how many wait in all. */
export interface RemovalBacklog {
  rows: PendingRemoval[];
  total: number;
}

/** The fleet, and whether the server had to cut it short. */
export interface AirhouseFleet {
  rows: AirhouseFleetRow[];
  /**
   * Tenants of deleted workspaces still to be removed. `null` for a grant bounded to some
   * orgs (a deleted workspace has none) and when the read failed (`removals_error`).
   */
  removals?: RemovalBacklog | null;
  removals_error?: string | null;
  /**
   * Which halves are incomplete, by cause. The read is capped and ordered in
   * SQL, so a truncated page is a defined prefix rather than an arbitrary
   * subset — but it is still a prefix, and the two causes need different words:
   * normally only the "no warehouse" half is cut, and saying "every
   * provisioned workspace is shown" is then true. When `provisioned` is set it
   * is not, and that sentence would assert the opposite of what happened.
   */
  truncated: FleetTruncation;
}

interface FleetTruncation {
  /** Workspaces without a warehouse were cut. The provisioned half is whole. */
  unprovisioned: boolean;
  /** The provisioned half hit its own cap, so a warehouse may be missing. */
  provisioned: boolean;
}

export async function listAirhouseFleet(): Promise<AirhouseFleet> {
  const response = await apiClient.get("/admin/airhouse");
  const data = response.data as AirhouseFleet | undefined;
  if (!data || !Array.isArray(data.rows)) {
    throw new Error(
      "GET /admin/airhouse did not return a fleet. The server is probably running a " +
        "build without this route — restart it."
    );
  }
  return data;
}

export async function provisionAirhouseTenant(workspaceId: string): Promise<AirhouseFleetRow> {
  const response = await apiClient.post(`/admin/workspaces/${workspaceId}/airhouse/provision`);
  return response.data as AirhouseFleetRow;
}

/** What a rotation answers: ids and a time, never a bearer. */
export interface RotatedServiceAccount {
  workspace_id: string;
  old_sa_id: string;
  new_sa_id: string;
  rotated_at: string;
}

export async function rotateAirhouseServiceAccount(
  workspaceId: string
): Promise<RotatedServiceAccount> {
  const response = await apiClient.post(`/admin/workspaces/${workspaceId}/airhouse/rotate-sa`);
  return response.data as RotatedServiceAccount;
}

/** What a cancel names: the statement's tenant and the pod that runs it. */
export interface CancelStatementRequest {
  tenant: string;
  /** The running row's `pod_address`. */
  pod: string;
}

/** What a delivered cancel answers. A statement that finished first completes normally. */
export interface CancelledStatement {
  query_id: string;
  tenant: string;
  pod: string;
  /** The statement's state when the pod delivered the signal. */
  state: string;
}

export async function cancelAirhouseStatement(
  queryId: string,
  request: CancelStatementRequest
): Promise<CancelledStatement> {
  const response = await apiClient.post(
    `/admin/airhouse/activity/${encodeURIComponent(queryId)}/cancel`,
    request
  );
  return response.data as CancelledStatement;
}

/** A workspace's tenant limits, with the server's defaults and what applies now. */
export async function getAirhouseLimits(workspaceId: string): Promise<TenantLimits> {
  const response = await apiClient.get(`/admin/workspaces/${workspaceId}/airhouse/limits`);
  return response.data as TenantLimits;
}

/**
 * Replace the workspace's override. A limit sent as `null` is cleared, back to the
 * server's default, so all three `null` removes every override.
 */
export async function setAirhouseLimits(
  workspaceId: string,
  limits: LimitValues
): Promise<TenantLimits> {
  const response = await apiClient.put(`/admin/workspaces/${workspaceId}/airhouse/limits`, limits);
  return response.data as TenantLimits;
}

/** Whether the workspace's tenant has structured engine logs on, on each pod. */
export async function getAirhouseDiagnosis(workspaceId: string): Promise<Diagnosis> {
  const response = await apiClient.get(`/admin/workspaces/${workspaceId}/airhouse/diagnostics`);
  return response.data as Diagnosis;
}

/** Turn them on for `minutes` (the engine's default when none). A second call restarts the clock. */
export async function startAirhouseDiagnosis(
  workspaceId: string,
  minutes?: number
): Promise<Diagnosis> {
  const response = await apiClient.post(
    `/admin/workspaces/${workspaceId}/airhouse/diagnostics`,
    minutes === undefined ? {} : { minutes }
  );
  return response.data as Diagnosis;
}

/** Turn them off. Idempotent. */
export async function stopAirhouseDiagnosis(workspaceId: string): Promise<Diagnosis> {
  const response = await apiClient.delete(`/admin/workspaces/${workspaceId}/airhouse/diagnostics`);
  return response.data as Diagnosis;
}

/** Whether the workspace's tenant maintenance is paused, and any pending run request. */
export async function getAirhouseMaintenance(workspaceId: string): Promise<TenantMaintenance> {
  const response = await apiClient.get(`/admin/workspaces/${workspaceId}/airhouse/maintenance`);
  return response.data as TenantMaintenance;
}

/** Pause with a reason, or resume. */
export async function setAirhouseMaintenance(
  workspaceId: string,
  change: MaintenanceChange
): Promise<TenantMaintenance> {
  const response = await apiClient.put(
    `/admin/workspaces/${workspaceId}/airhouse/maintenance`,
    change
  );
  return response.data as TenantMaintenance;
}

/** Ask for the tenant to be maintained first in the next cycle. Starts nothing by itself. */
export async function runAirhouseMaintenance(workspaceId: string): Promise<TenantMaintenance> {
  const response = await apiClient.post(
    `/admin/workspaces/${workspaceId}/airhouse/maintenance/run`
  );
  return response.data as TenantMaintenance;
}
