import { useState } from "react";
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { PauseScope } from "@/types/appPauses";
import { PauseFields } from "./PauseFields";
import {
  type DurationId,
  type PauseChoice,
  type PauseTarget,
  pauseCopy,
  reasonProblem
} from "./pauses";

export interface PauseDialogProps {
  open: boolean;
  /** `pause` takes a reason and a duration; `resume` is a confirm that names what restarts. */
  mode: "pause" | "resume";
  /** What is being paused or resumed. For a function, `scope` is what a resume restarts and
   *  the default of a pause. */
  target: PauseTarget;
  /** Offer "Everything" or "Schedule only": only for a function that has a schedule. */
  scopeChoice?: boolean;
  /** A function's reason is mandatory; the app's is optional. */
  reasonRequired: boolean;
  pending: boolean;
  /** Why the server refused, said inside the dialog, which stays open. */
  error: string | null;
  onConfirm: (choice: PauseChoice) => void;
  onCancel: () => void;
  /** The dialog's testid; every control hangs off it. */
  testId: string;
}

/**
 * The one dialog every pause goes through: the app's, a function's, a schedule's.
 *
 * It is a plain single step — the fields, the sentence naming what will be refused, Cancel
 * and the verb — and it stays open while a request is out and after a refusal, so the
 * reason typed is not lost to a failure. A resume has no fields: it names what starts again.
 * The content unmounts with the dialog, which is what forgets the last choice.
 */
export const PauseDialog = (props: PauseDialogProps) => (
  <AlertDialog
    open={props.open}
    onOpenChange={(open) => !open && !props.pending && props.onCancel()}
  >
    <AlertDialogContent className='gap-5 sm:max-w-md' data-testid={props.testId}>
      <PauseSteps {...props} />
    </AlertDialogContent>
  </AlertDialog>
);

const PauseSteps = ({
  mode,
  target,
  scopeChoice = false,
  reasonRequired,
  pending,
  error,
  onConfirm,
  onCancel,
  testId
}: PauseDialogProps) => {
  const pausing = mode === "pause";
  const [reason, setReason] = useState("");
  const [duration, setDuration] = useState<DurationId>("until-resumed");
  const [scope, setScope] = useState<PauseScope>(target.kind === "function" ? target.scope : "all");

  // What the sentence and the verb describe: the choice as it stands.
  const aimed: PauseTarget = target.kind === "function" && pausing ? { ...target, scope } : target;
  const copy = pauseCopy(aimed, pausing, duration);
  const problem = pausing ? reasonProblem(reason, reasonRequired) : null;
  // An untouched required reason is not yet an error: say what is wanted only once typed.
  const showProblem = problem !== null && reason !== "";

  return (
    <>
      <div className='flex flex-col gap-3'>
        <AlertDialogTitle>{copy.title}</AlertDialogTitle>
        {pausing && (
          <PauseFields
            testId={testId}
            scopeChoice={scopeChoice}
            reasonRequired={reasonRequired}
            pending={pending}
            reason={reason}
            onReason={setReason}
            problem={showProblem ? problem : null}
            duration={duration}
            onDuration={setDuration}
            scope={scope}
            onScope={setScope}
          />
        )}
        <AlertDialogDescription data-testid={`${testId}-consequence`}>
          {copy.consequence}
        </AlertDialogDescription>
        {error && (
          <p
            role='alert'
            className={cn("text-xs", ADMIN_TONE.danger.text)}
            data-testid={`${testId}-error`}
          >
            {error}
          </p>
        )}
      </div>
      <div className='flex justify-end gap-2'>
        <Button
          variant='ghost'
          disabled={pending}
          onClick={onCancel}
          data-testid={`${testId}-cancel`}
        >
          Cancel
        </Button>
        <Button
          disabled={pending || problem !== null}
          onClick={() => onConfirm({ reason, duration, scope })}
          data-testid={`${testId}-ok`}
        >
          {pending ? "Working…" : copy.confirm}
        </Button>
      </div>
    </>
  );
};
