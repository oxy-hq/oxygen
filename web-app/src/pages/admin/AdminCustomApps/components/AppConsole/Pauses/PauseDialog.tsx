import { useState } from "react";
import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle
} from "@/components/ui/shadcn/alert-dialog";
import { Button } from "@/components/ui/shadcn/button";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { Label } from "@/components/ui/shadcn/label";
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
  /** On a resume, offer to drop the queued runs the pause held instead of starting them:
   *  only for the app's own pause, which holds every queued run of the app. */
  discardChoice?: boolean;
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
  discardChoice = false,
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
  const [discard, setDiscard] = useState(false);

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
        {!pausing && discardChoice && (
          <DiscardChoice
            testId={testId}
            checked={discard}
            pending={pending}
            onChange={setDiscard}
          />
        )}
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
      <PauseActions
        testId={testId}
        pending={pending}
        blocked={problem !== null}
        label={discard ? `${copy.confirm} and discard` : copy.confirm}
        onCancel={onCancel}
        onConfirm={() => onConfirm({ reason, duration, scope, discard })}
      />
    </>
  );
};

/** On a resume: drop the queued runs the pause held instead of starting them. */
const DiscardChoice = ({
  testId,
  checked,
  pending,
  onChange
}: {
  testId: string;
  checked: boolean;
  pending: boolean;
  onChange: (discard: boolean) => void;
}) => (
  <div className='flex items-start gap-2'>
    <Checkbox
      id={`${testId}-discard`}
      checked={checked}
      disabled={pending}
      onCheckedChange={(v) => onChange(v === true)}
      className='mt-0.5'
      data-testid={`${testId}-discard`}
    />
    <Label
      htmlFor={`${testId}-discard`}
      className='cursor-pointer font-normal text-muted-foreground leading-snug'
    >
      Discard the queued runs instead. They end as cancelled and are not retried; a run already
      running, or held by another pause, is left alone.
    </Label>
  </div>
);

/** Cancel and the verb; both wait while a request is out. */
const PauseActions = ({
  testId,
  pending,
  blocked,
  label,
  onCancel,
  onConfirm
}: {
  testId: string;
  pending: boolean;
  blocked: boolean;
  label: string;
  onCancel: () => void;
  onConfirm: () => void;
}) => (
  <div className='flex justify-end gap-2'>
    <Button variant='ghost' disabled={pending} onClick={onCancel} data-testid={`${testId}-cancel`}>
      Cancel
    </Button>
    <Button disabled={pending || blocked} onClick={onConfirm} data-testid={`${testId}-ok`}>
      {pending ? "Working…" : label}
    </Button>
  </div>
);
