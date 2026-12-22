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
import { heldLabel } from "./pausesModel";

/** An org the functions kill switch holds, as the pauses list groups it. */
export interface HeldOrg {
  orgId: string;
  label: string;
  apps: number;
  heldRuns: number;
}

/**
 * The confirm in front of dropping what an org's kill switch holds: says what ends, what is
 * left alone, and that the flag itself stays on.
 */
export const DiscardOrgDialog = ({
  org,
  pending,
  onClose,
  onConfirm
}: {
  org: HeldOrg | null;
  pending: boolean;
  onClose: () => void;
  onConfirm: (org: HeldOrg) => void;
}) => (
  <AlertDialog open={org !== null} onOpenChange={(open) => !open && onClose()}>
    <AlertDialogContent data-testid='admin-internal-jobs-org-discard-dialog'>
      <AlertDialogHeader>
        <AlertDialogTitle>Discard held runs</AlertDialogTitle>
        <AlertDialogDescription>
          {org ? (
            <>
              The queued runs pause_app_functions holds for{" "}
              <span className='font-medium text-foreground'>{org.label}</span> (
              {heldLabel(org.heldRuns)}) end as cancelled and are never retried. A run already
              running, or held by another pause, is left alone. The org stays paused: turn the flag
              off for it afterwards, and only what queues from now on will start.
            </>
          ) : null}
        </AlertDialogDescription>
      </AlertDialogHeader>
      <AlertDialogFooter>
        <AlertDialogCancel>Cancel</AlertDialogCancel>
        <AlertDialogAction
          disabled={pending}
          onClick={() => org && onConfirm(org)}
          data-testid='admin-internal-jobs-org-discard-confirm'
        >
          Discard
        </AlertDialogAction>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
);
