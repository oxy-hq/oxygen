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
  useChangeAirhouseMaintenance
} from "@/hooks/api/airhouse/useAdminAirhouse";
import { ExpandableText } from "../../AdminAirhouseStats/components/ExpandableText";
import { MAX_REASON_CHARS, PAUSE_COPY, parsePause } from "../maintenanceModel";

interface Props {
  workspaceId: string;
  workspaceName: string;
  onClose: () => void;
}

const buttonClass =
  "inline-flex items-center gap-1 border px-3 py-1.5 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50";

/** Pause a tenant's maintenance: a reason, and optionally when the pause ends by itself. */
export const PauseMaintenanceDialog = ({ workspaceId, workspaceName, onClose }: Props) => {
  const [reason, setReason] = useState("");
  const [until, setUntil] = useState("");
  const [error, setError] = useState<string | null>(null);
  const change = useChangeAirhouseMaintenance(workspaceId);

  const parsed = parsePause({ reason, until }, Date.now());
  const canSave = parsed.change !== null && !change.isPending;

  const submit = async () => {
    // Read the clock again: the end may have passed since the last keystroke.
    const { change: body } = parsePause({ reason, until }, Date.now());
    if (!body) return;
    setError(null);
    try {
      await change.mutateAsync(body);
      toast.success(`Maintenance paused for ${workspaceName}`);
      onClose();
    } catch (err) {
      setError(airhouseErrorMessage(err, "Could not pause maintenance."));
    }
  };

  return (
    <Dialog open onOpenChange={(open) => !open && !change.isPending && onClose()}>
      <DialogContent data-testid='admin-airhouse-maintenance-dialog'>
        <DialogHeader>
          <DialogTitle>Pause maintenance for {workspaceName}</DialogTitle>
          <DialogDescription>{PAUSE_COPY} Queries and writes are not affected.</DialogDescription>
        </DialogHeader>

        <form
          className='flex flex-col gap-3'
          onSubmit={(e) => {
            e.preventDefault();
            if (canSave) void submit();
          }}
        >
          <ReasonField value={reason} onChange={setReason} />
          <UntilField value={until} error={parsed.untilError} onChange={setUntil} />

          {error !== null && (
            <div
              className='text-destructive'
              role='alert'
              data-testid='admin-airhouse-maintenance-save-error'
            >
              <ExpandableText text={error} />
            </div>
          )}

          <DialogFooter className='gap-2'>
            <button
              type='button'
              onClick={onClose}
              disabled={change.isPending}
              className={buttonClass}
              data-testid='admin-airhouse-maintenance-cancel'
            >
              Cancel
            </button>
            <button
              type='submit'
              disabled={!canSave}
              className={buttonClass}
              data-testid='admin-airhouse-maintenance-submit'
            >
              {change.isPending ? "Pausing…" : "Pause"}
            </button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
};

/** Why maintenance is being paused. Required: the engine refuses a pause without one. */
const ReasonField = ({ value, onChange }: { value: string; onChange: (v: string) => void }) => (
  <div className='flex flex-col gap-1'>
    <label htmlFor='admin-airhouse-maintenance-reason-input' className='font-medium text-xs'>
      Reason
    </label>
    <Input
      id='admin-airhouse-maintenance-reason-input'
      autoComplete='off'
      required
      maxLength={MAX_REASON_CHARS}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      data-testid='admin-airhouse-maintenance-reason-input'
    />
    <p className='text-muted-foreground text-xs'>
      Airhouse shows it without a sign-in. No secrets or customer data.
    </p>
  </div>
);

/** When the pause ends by itself; empty for never. */
const UntilField = ({
  value,
  error,
  onChange
}: {
  value: string;
  error: string | null;
  onChange: (v: string) => void;
}) => (
  <div className='flex flex-col gap-1'>
    <label htmlFor='admin-airhouse-maintenance-until-input' className='font-medium text-xs'>
      Until <span className='text-muted-foreground'>(your time, optional)</span>
    </label>
    <Input
      id='admin-airhouse-maintenance-until-input'
      type='datetime-local'
      value={value}
      aria-invalid={error !== null}
      onChange={(e) => onChange(e.target.value)}
      data-testid='admin-airhouse-maintenance-until-input'
    />
    {error && (
      <p
        className='text-destructive text-xs'
        role='alert'
        data-testid='admin-airhouse-maintenance-until-error'
      >
        {error}
      </p>
    )}
  </div>
);
