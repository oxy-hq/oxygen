import { KeyIcon, WrenchIcon } from "@phosphor-icons/react";
import { useState } from "react";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { tenantActionsOf } from "../tenantActions";
import { RepairTenantDialog } from "./RepairTenantDialog";
import { RotateServiceAccountDialog } from "./RotateServiceAccountDialog";

const buttonClass =
  "inline-flex items-center gap-1 border px-2 py-1 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50";

/** The actions a provisioned warehouse offers (`tenantActionsOf`), each behind a confirm. */
export const AirhouseTenantActions = ({ row }: { row: AirhouseFleetRow }) => {
  const [dialog, setDialog] = useState<"rotate" | "repair" | null>(null);
  const actions = tenantActionsOf(row);
  if (actions.length === 0) return null;

  return (
    <div className='flex flex-wrap gap-2' data-testid='admin-airhouse-tenant-actions'>
      {actions.includes("rotate") && (
        <button
          type='button'
          onClick={() => setDialog("rotate")}
          className={buttonClass}
          data-testid='admin-airhouse-rotate'
        >
          <KeyIcon className='size-3' />
          Rotate service account
        </button>
      )}
      {actions.includes("repair") && (
        <button
          type='button'
          onClick={() => setDialog("repair")}
          className={buttonClass}
          data-testid='admin-airhouse-repair'
        >
          <WrenchIcon className='size-3' />
          Repair
        </button>
      )}
      <RotateServiceAccountDialog
        workspaceId={row.workspace_id}
        workspaceName={row.workspace_name}
        open={dialog === "rotate"}
        onOpenChange={(open) => setDialog(open ? "rotate" : null)}
      />
      <RepairTenantDialog
        workspaceId={row.workspace_id}
        workspaceName={row.workspace_name}
        open={dialog === "repair"}
        onOpenChange={(open) => setDialog(open ? "repair" : null)}
      />
    </div>
  );
};
