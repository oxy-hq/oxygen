import { ProhibitIcon } from "@phosphor-icons/react";
import { useState } from "react";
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
  airhouseErrorStatus,
  useCancelAirhouseStatement
} from "@/hooks/api/airhouse/useAdminAirhouse";
import {
  CANCEL_EXPLAINER,
  type CancelTarget,
  deploymentCannotCancel,
  offReason
} from "../../cancelModel";

interface Props {
  target: CancelTarget;
  /** Why cancel is off on this deployment, once a try said so. */
  off: string | null;
  /** Called with the reason when a try says the whole deployment cannot cancel. */
  onOff: (reason: string) => void;
}

/** Cancel one statement: a button, and a confirm that says what it does. */
export const CancelStatementButton = ({ target, off, onOff }: Props) => {
  const [open, setOpen] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = useCancelAirhouseStatement(target.queryId);

  const handleConfirm = async (e: React.MouseEvent) => {
    e.preventDefault();
    setError(null);
    try {
      await cancel.mutateAsync({ tenant: target.tenant, pod: target.pod });
      toast.success("Cancel sent. The statement stops if it is still running.");
      setOpen(false);
    } catch (err) {
      const message = airhouseErrorMessage(err, "Cancel failed.");
      if (deploymentCannotCancel(airhouseErrorStatus(err))) onOff(offReason(message));
      setError(message);
      toast.error(message);
    }
  };

  return (
    <>
      <button
        type='button'
        onClick={() => {
          setError(null);
          setOpen(true);
        }}
        disabled={off !== null}
        title={off ?? "Cancel this statement"}
        className='inline-flex items-center gap-1 border px-1.5 py-0.5 text-xs outline-none transition-colors hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50 disabled:opacity-50'
        data-testid='admin-airhouse-cancel'
      >
        <ProhibitIcon className='size-3' />
        Cancel
      </button>
      {off !== null && (
        <span className='sr-only' data-testid='admin-airhouse-cancel-off'>
          {off}
        </span>
      )}
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent data-testid='admin-airhouse-cancel-dialog'>
          <AlertDialogHeader>
            <AlertDialogTitle>Cancel this statement?</AlertDialogTitle>
            <AlertDialogDescription asChild>
              <div className='space-y-2'>
                <p data-testid='admin-airhouse-cancel-target'>
                  {target.workspaceName ?? target.tenant} on {target.podLabel}.
                </p>
                <ul className='list-disc pl-4'>
                  {CANCEL_EXPLAINER.map((line) => (
                    <li key={line}>{line}</li>
                  ))}
                </ul>
                {error !== null && (
                  <p
                    className='text-destructive'
                    role='alert'
                    data-testid='admin-airhouse-cancel-error'
                  >
                    {error}
                  </p>
                )}
              </div>
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={cancel.isPending} data-testid='admin-airhouse-cancel-keep'>
              Keep running
            </AlertDialogCancel>
            <AlertDialogAction
              onClick={handleConfirm}
              disabled={cancel.isPending}
              data-testid='admin-airhouse-cancel-confirm'
            >
              {cancel.isPending ? "Cancelling…" : "Cancel statement"}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
};
