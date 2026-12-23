import { useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { Button } from "@/components/ui/shadcn/button";
import { useRunMailAgain } from "@/hooks/api/customApps/useAppMail";
import type { MailMessage } from "@/types/appMail";
import { deliveryNote, refusalMessage } from "../mailModel";

/** Run the function again with a message it failed on, after a confirm that names it. */
export const RunAgainButton = ({
  appId,
  environment,
  receiver,
  message
}: {
  appId: string;
  environment: string;
  receiver: string | null;
  message: Pick<MailMessage, "id">;
}) => {
  const [open, setOpen] = useState(false);
  const run = useRunMailAgain(appId, environment);
  const confirm = () =>
    run.mutate(message.id, {
      onSuccess: (answer) => {
        setOpen(false);
        if (answer.outcome !== "delivered") return toast.info(deliveryNote(answer, receiver));
        toast.success("Running again");
      },
      onError: (err) => toast.error(refusalMessage(err, "Couldn't run it again."))
    });

  return (
    <>
      <Button
        type='button'
        size='sm'
        className='h-7 px-2 text-xs'
        onClick={() => setOpen(true)}
        data-testid='apps-console-mail-run-again'
      >
        Run again
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title={`Run ${receiver ?? "the function"} again?`}
        confirmLabel='Run again'
        isPending={run.isPending}
        onConfirm={confirm}
        testId='apps-console-mail-run-dialog'
      >
        <p>The function runs again with the same message.</p>
      </ConfirmDialog>
    </>
  );
};
