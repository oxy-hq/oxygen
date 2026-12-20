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
  useRotateAirhouseServiceAccount
} from "@/hooks/api/airhouse/useAdminAirhouse";

interface Props {
  workspaceId: string;
  workspaceName: string;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

/**
 * Confirms before replacing a warehouse's service account.
 *
 * The old account is revoked first, so its bearer stops working at once; if
 * the step after that fails, the workspace has no working account until the
 * rotation is run again. Saying so here is what makes running it again the
 * obvious answer to a failure toast.
 */
export const RotateServiceAccountDialog = ({
  workspaceId,
  workspaceName,
  open,
  onOpenChange
}: Props) => {
  const rotate = useRotateAirhouseServiceAccount(workspaceId);

  const handleConfirm = async (e: React.MouseEvent) => {
    e.preventDefault();
    try {
      await rotate.mutateAsync();
      toast.success(`Service account rotated for ${workspaceName}`);
      onOpenChange(false);
    } catch (err) {
      toast.error(airhouseErrorMessage(err, "Rotation failed. Run it again."));
    }
  };

  return (
    <AlertDialog open={open} onOpenChange={onOpenChange}>
      <AlertDialogContent data-testid='admin-airhouse-rotate-dialog'>
        <AlertDialogHeader>
          <AlertDialogTitle>Rotate the service account for {workspaceName}?</AlertDialogTitle>
          <AlertDialogDescription>
            The old bearer stops working now. Running connections are not cut, and credentials
            already handed out keep working until they expire. If it fails partway, run it again.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={rotate.isPending} data-testid='admin-airhouse-rotate-cancel'>
            Cancel
          </AlertDialogCancel>
          <AlertDialogAction
            onClick={handleConfirm}
            disabled={rotate.isPending}
            data-testid='admin-airhouse-rotate-confirm'
          >
            {rotate.isPending ? "Rotating…" : "Rotate"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
};
