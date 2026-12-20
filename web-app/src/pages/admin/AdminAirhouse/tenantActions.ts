import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { severityOf } from "./severity";

/**
 * What staff can do to one warehouse from the console.
 *
 * - `rotate` replaces the service account. It needs one to replace, so a tenant
 *   without a usable account does not offer it: the server would refuse.
 * - `repair` runs provisioning again, which finishes what a failed or half-made
 *   tenant is missing. Only a tenant the page already calls broken or degraded
 *   offers it; a healthy one has nothing to repair.
 *
 * A tenant being deleted offers neither: both would fight the delete.
 */
export type TenantAction = "rotate" | "repair";

export function tenantActionsOf(row: AirhouseFleetRow): TenantAction[] {
  if (row.status === "none" || row.status === "pending_delete") return [];
  const actions: TenantAction[] = [];
  if (row.service_account_ready) actions.push("rotate");
  if (severityOf(row) !== "healthy") actions.push("repair");
  return actions;
}
