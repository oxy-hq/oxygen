import { useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { Button } from "@/components/ui/shadcn/button";
import { useDiscardMail } from "@/hooks/api/customApps/useAppMail";
import type { MailMessage } from "@/types/appMail";
import { NO_SUBJECT, refusalMessage } from "./mailModel";

/** Discard one held message, after a confirm: there is no getting it back. */
export const DiscardMailButton = ({
  appId,
  environment,
  message,
  onDiscarded
}: {
  appId: string;
  environment: string;
  message: Pick<MailMessage, "id" | "from" | "subject">;
  onDiscarded: () => void;
}) => {
  const [open, setOpen] = useState(false);
  const discard = useDiscardMail(appId, environment);
  const confirm = () =>
    discard.mutate(message.id, {
      onSuccess: () => {
        toast.success("Discarded");
        setOpen(false);
        onDiscarded();
      },
      onError: (err) => toast.error(refusalMessage(err, "Couldn't discard the message."))
    });

  return (
    <>
      <Button
        type='button'
        variant='ghost'
        size='sm'
        className='h-7 px-2 text-xs'
        onClick={() => setOpen(true)}
        data-testid='apps-console-mail-discard'
      >
        Discard
      </Button>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title='Discard this message?'
        confirmLabel='Discard'
        cancelLabel='Keep'
        destructive
        isPending={discard.isPending}
        onConfirm={confirm}
        testId='apps-console-mail-discard-dialog'
      >
        <p>
          “{message.subject || NO_SUBJECT}” from {message.from ?? "an unknown sender"} is deleted
          and cannot be brought back.
        </p>
      </ConfirmDialog>
    </>
  );
};
