import type { Statement, TenantNames } from "@/services/api/airhouseMonitor";

/** A statement the pod can still signal: it has not finished. Every listed state is one. */
const CANCELLABLE: ReadonlySet<Statement["state"]> = new Set([
  "queued",
  "waiting_write_lock",
  "running"
]);

/** What a cancel names, taken from a running row. */
export interface CancelTarget {
  queryId: string;
  tenant: string;
  /** The pod's `ip:port`. */
  pod: string;
  /** The pod's name, for the dialog. */
  podLabel: string;
  workspaceName: string | null;
}

/**
 * The target a row's Cancel control acts on, or `null` when the row has none:
 * it names no tenant (the tenant page's rows), or the server sent no pod
 * address to aim at. A row with no target shows no control.
 */
export function cancelTargetOf(row: Statement & Partial<TenantNames>): CancelTarget | null {
  if (!CANCELLABLE.has(row.state)) return null;
  if (!row.tenant_id || !row.pod_address) return null;
  return {
    queryId: row.query_id,
    tenant: row.tenant_id,
    pod: row.pod_address,
    podLabel: row.pod,
    workspaceName: row.workspace_name ?? null
  };
}

/**
 * The statuses that say this whole deployment cannot cancel, whichever row is
 * tried: 409 (the pods have no monitoring token) and 501 (an Airhouse too old to
 * have the route). The other failures are about one statement or one moment.
 */
export const deploymentCannotCancel = (status: number | undefined): boolean =>
  status === 409 || status === 501;

/** The short reason shown on a disabled control, from the server's own words. */
export function offReason(serverMessage: string): string {
  return `Cancel is off: ${serverMessage}`;
}

/** The plain sentence under the dialog's title: what cancelling does, and what it does not. */
export const CANCEL_EXPLAINER = [
  "The client gets an error and keeps its connection.",
  "A write that already committed stays committed, so check before running it again.",
  "A statement that finishes first completes normally."
] as const;
