import { useState } from "react";
import { toast } from "sonner";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import { Input } from "@/components/ui/shadcn/input";
import {
  airhouseErrorMessage,
  useSetAirhouseDiagnosis
} from "@/hooks/api/airhouse/useAdminAirhouse";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import {
  DEFAULT_MINUTES,
  type Diagnosis,
  parseMinutes,
  stateCopy,
  whereLogsGo
} from "../diagnosisModel";

const buttonClass =
  "inline-flex items-center gap-1 border px-3 py-1.5 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

interface Props {
  workspaceId: string;
  workspaceName: string;
  /** What the panel knows now, for the limit and for what turning on again does. */
  current: Diagnosis;
  onClose: () => void;
}

/**
 * Turn a tenant's diagnosis logs on for a few minutes. One field, the minutes. Turning on
 * a switch that is already on starts the clock again, and the dialog says so. When no
 * pod takes it, the dialog stays open and says why, in the words of the state.
 */
export const DiagnosisDialog = ({ workspaceId, workspaceName, current, onClose }: Props) => {
  const [text, setText] = useState("");
  const [error, setError] = useState<string | null>(null);
  const set = useSetAirhouseDiagnosis(workspaceId);
  const parsed = parseMinutes(text, current.max_minutes);
  const already = current.state === "on";

  const submit = async () => {
    if (!parsed.ok) return;
    setError(null);
    try {
      const answer = await set.mutateAsync({ on: true, minutes: parsed.minutes });
      if (answer.state === "on") {
        toast.success(`Diagnosis logs on for ${workspaceName}`);
        onClose();
      } else {
        setError(stateCopy(answer.state).text);
      }
    } catch (err) {
      setError(airhouseErrorMessage(err, "Could not turn the logs on."));
    }
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !set.isPending && onClose()}>
      <DialogContent data-testid='admin-airhouse-diagnosis-dialog'>
        <DialogHeader>
          <DialogTitle>Diagnosis logs for {workspaceName}</DialogTitle>
          <DialogDescription data-testid='admin-airhouse-diagnosis-dialog-where'>
            {whereLogsGo(current.log_target)}
          </DialogDescription>
        </DialogHeader>
        <form
          className='flex flex-col gap-3'
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          <div className='flex flex-col gap-1'>
            <label htmlFor='admin-airhouse-diagnosis-minutes' className='font-medium text-xs'>
              Minutes
            </label>
            <Input
              id='admin-airhouse-diagnosis-minutes'
              inputMode='numeric'
              autoComplete='off'
              value={text}
              placeholder={String(current.default_minutes || DEFAULT_MINUTES)}
              aria-invalid={!parsed.ok}
              onChange={(e) => setText(e.target.value)}
              data-testid='admin-airhouse-diagnosis-minutes'
            />
            {parsed.ok ? (
              <p
                className='text-muted-foreground text-xs'
                data-testid='admin-airhouse-diagnosis-minutes-help'
              >
                {already ? "It is on now: this starts the clock again. " : ""}1 to{" "}
                {current.max_minutes} minutes. It turns itself off.
              </p>
            ) : (
              <p
                className='text-destructive text-xs'
                role='alert'
                data-testid='admin-airhouse-diagnosis-minutes-error'
              >
                {parsed.error}
              </p>
            )}
          </div>

          {error !== null && (
            <div
              className='text-destructive'
              role='alert'
              data-testid='admin-airhouse-diagnosis-start-error'
            >
              <ExpandableText text={error} />
            </div>
          )}

          <DialogFooter className='gap-2'>
            <button
              type='button'
              onClick={onClose}
              disabled={set.isPending}
              className={buttonClass}
              data-testid='admin-airhouse-diagnosis-cancel'
            >
              Cancel
            </button>
            <button
              type='submit'
              disabled={!parsed.ok || set.isPending}
              className={buttonClass}
              data-testid='admin-airhouse-diagnosis-start'
            >
              {set.isPending ? "Turning on…" : "Turn on"}
            </button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
};
