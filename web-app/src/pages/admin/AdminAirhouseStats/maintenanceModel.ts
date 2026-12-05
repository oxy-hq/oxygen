import type { MaintenanceRun, TenantNames } from "@/services/api/airhouseMonitor";
import { tenantName } from "./format";

/** A run that planned work and merged none of it. Dry runs merge nothing by design. */
export const mergedNothing = (run: MaintenanceRun): boolean =>
  !run.dry_run &&
  run.files_eliminated === 0 &&
  (run.backlog_files_before > 0 || run.stop_reason.toLowerCase() === "stalled");

export interface TenantOption {
  id: string;
  label: string;
}

/** The tenants in the lists, by name, for the filter. The selected one is always offered. */
export function tenantOptions(rows: TenantNames[], selected: string | null): TenantOption[] {
  const byId = new Map<string, string>();
  for (const row of rows) byId.set(row.tenant_id, tenantName(row));
  if (selected && !byId.has(selected)) byId.set(selected, selected);
  return [...byId]
    .map(([id, label]) => ({ id, label }))
    .sort((a, b) => a.label.localeCompare(b.label));
}

/** Rows of one tenant, or all rows with no tenant chosen. */
export function forTenant<T extends { tenant_id: string }>(rows: T[], tenant: string | null): T[] {
  return tenant ? rows.filter((row) => row.tenant_id === tenant) : rows;
}
