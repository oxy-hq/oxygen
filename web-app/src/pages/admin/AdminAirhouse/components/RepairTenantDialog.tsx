import { toast } from "sonner";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import {
  airhouseErrorMessage,
  useProvisionAirhouseTenant
} from "@/hooks/api/airhouse/useAdminAirhouse";

interface Props {
  workspaceId: string;
  workspaceName: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/**
 * Confirms before repairing a tenant that did not finish provisioning.
 *
 * Repair is provisioning run again, which is safe to repeat: it finishes what is
 * missing (the tenant itself, its active status, its service account) and leaves
 * what works as it is.
 */
export const RepairTenantDialog = ({ workspaceId, workspaceName, open, onOpenChange }: Props) => {
  const repair = useProvisionAirhouseTenant(workspaceId);

  const handleConfirm = async (e: React.MouseEvent) => {
    e.preventDefault();
    try {
      await repair.mutateAsync();
      toast.success(`Warehouse repaired for ${workspaceName}`);
      onOpenChange(false);
    } catch (err) {
      toast.error(airhouseErrorMessage(err, "Repair failed. Run it again."));
    }
  };

  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent data-testid='admin-airhouse-repair-dialog'>
        <AlertDialogHeader>
          <AlertDialogTitle>Repair the warehouse for {workspaceName}?</AlertDialogTitle>
          <AlertDialogDescription>
            Runs provisioning again. It finishes whatever is missing and leaves the rest as it is,
            so it is safe to run twice.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={repair.isPending} data-testid='admin-airhouse-repair-cancel'>
            Cancel
          </AlertDialogCancel>
          <AlertDialogAction
            onClick={handleConfirm}
            disabled={repair.isPending}
            data-testid='admin-airhouse-repair-confirm'
          >
            {repair.isPending ? "Repairing…" : "Repair"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
};
