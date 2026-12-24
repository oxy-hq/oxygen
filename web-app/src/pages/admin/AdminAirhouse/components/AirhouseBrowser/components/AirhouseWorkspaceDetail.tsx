import { WarehouseIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { cn } from "@/libs/shadcn/utils";
import { AdminStatusPill } from "@/pages/admin/components/AdminStatusPill";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { isProvisioned } from "../../../airhouseBrowserModel";
import { credentialAge } from "../../../credentialAge";
import { AirhouseFacts } from "../../AirhouseFleetRowDetail";
import { AirhouseTenantActions } from "../../AirhouseTenantActions";
import { AirhouseTenantDiagnosis } from "../../AirhouseTenantDiagnosis";
import { AirhouseTenantLimits } from "../../AirhouseTenantLimits";
import { AirhouseTenantMaintenance } from "../../AirhouseTenantMaintenance";
import { ProvisionConfirmDialog } from "../../ProvisionConfirmDialog";

/**
 * One workspace's warehouse: the facts the triage row opens into, given the whole pane.
 *
 * A workspace without one gets a sentence and the one action that applies, behind the
 * same confirm the overview's rows use: provisioning creates an external resource and
 * spends a global tenant name, so a column of keyboard selection is no place for it to
 * be one keypress.
 */
export const AirhouseWorkspaceDetail = ({ row }: { row: AirhouseFleetRow }) => {
  const [confirming, setConfirming] = useState(false);

  if (!isProvisioned(row)) {
    return (
      <div className='flex flex-col gap-3' data-testid='admin-airhouse-workspace-detail'>
        <h2 className='truncate font-semibold text-md'>{row.workspace_name}</h2>
        <p
          className='text-muted-foreground text-xs'
          data-testid='admin-airhouse-workspace-detail-none'
        >
          No warehouse. Queries from this workspace have nowhere to run until one is provisioned.
        </p>
        <div>
          <button
            type='button'
            onClick={() => setConfirming(true)}
            className='inline-flex items-center gap-1 border px-2 py-1 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50'
            data-testid='admin-airhouse-workspace-detail-provision'
          >
            <WarehouseIcon className='size-3' />
            Provision a warehouse
          </button>
        </div>
        <ProvisionConfirmDialog
          workspaceId={row.workspace_id}
          workspaceName={row.workspace_name}
          orgName={row.org_name}
          open={confirming}
          onOpenChange={setConfirming}
        />
      </div>
    );
  }

  const age = credentialAge(row);
  return (
    <div className='flex min-w-0 flex-col gap-4' data-testid='admin-airhouse-workspace-detail'>
      <div className='flex flex-wrap items-center gap-2'>
        <h2 className='truncate font-semibold text-md'>{row.workspace_name}</h2>
        <span className='flex items-center gap-1.5'>
          {!row.service_account_ready && (
            <AdminStatusPill tone='danger' label='no service account' />
          )}
          <AdminStatusPill tone={row.status === "active" ? "ok" : "warn"} label={row.status} />
        </span>
      </div>

      <div className='flex flex-wrap items-center gap-x-4 gap-y-1 text-muted-foreground text-xs'>
        <span className='flex items-center gap-1'>
          Tenant <CopyableId value={row.tenant_id} head={16} />
        </span>
        {/* Labelled like the table's column: the value can be "never · 400d old" or a
            dash, which read wrong as the end of a sentence. */}
        <span className='flex items-center gap-1'>
          SA rotated
          <span
            className={cn("tabular-nums", age.overdue ? "text-warning" : "text-foreground")}
            data-testid='admin-airhouse-workspace-detail-rotation'
          >
            {age.label}
          </span>
        </span>
      </div>

      <AirhouseTenantActions row={row} />

      {row.status !== "pending_delete" && <AirhouseTenantLimits row={row} />}
      {row.status !== "pending_delete" && <AirhouseTenantDiagnosis row={row} />}
      {row.status !== "pending_delete" && <AirhouseTenantMaintenance row={row} />}

      <AirhouseFacts row={row} className='border-t pt-3 xl:grid-cols-3' />
    </div>
  );
};
