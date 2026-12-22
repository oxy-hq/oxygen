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
import type { QueuePause } from "@/services/api/internalJobs";
import { heldLabel, pauseTitle, resumeCaveat } from "./pausesModel";

/** The confirm in front of Resume: names the pause and what starts moving again. */
export const ResumeDialog = ({
  pause,
  pending,
  onClose,
  onConfirm
}: {
  pause: QueuePause | null;
  pending: boolean;
  onClose: () => void;
  onConfirm: (pause: QueuePause) => void;
}) => (
  <AlertDialog open={pause !== null} onOpenChange={(open) => !open && onClose()}>
    <AlertDialogContent data-testid='admin-internal-jobs-resume-dialog'>
      <AlertDialogHeader>
        <AlertDialogTitle>Resume work</AlertDialogTitle>
        <AlertDialogDescription>
          {pause ? (
            <>
              <span className='font-medium text-foreground'>{pauseTitle(pause)}</span> starts again.
              Runs held behind this pause ({heldLabel(pause.held_runs)}) become claimable now.
              {resumeCaveat(pause) ? <> {resumeCaveat(pause)}</> : null}
            </>
          ) : null}
        </AlertDialogDescription>
      </AlertDialogHeader>
      <AlertDialogFooter>
        <AlertDialogCancel>Cancel</AlertDialogCancel>
        <AlertDialogAction
          disabled={pending}
          onClick={() => pause && onConfirm(pause)}
          data-testid='admin-internal-jobs-resume-confirm'
        >
          Resume
        </AlertDialogAction>
      </AlertDialogFooter>
    </AlertDialogContent>
  </AlertDialog>
);
