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
import { Button } from "@/components/ui/shadcn/button";
import { useDiscardMail } from "@/hooks/api/customApps/useAppMail";
import type { HeldMail } from "@/types/appMail";
import { refusalMessage } from "./mailModel";

/** Discard one held message, after a confirm: there is no getting it back. */
export const DiscardMailButton = ({
  appId,
  environment,
  message
}: {
  appId: string;
  environment: string;
  message: HeldMail;
}) => {
  const [open, setOpen] = useState(false);
  const discard = useDiscardMail(appId, environment);
  const confirm = () =>
    discard.mutate(message.id, {
      onError: (err) => toast.error(refusalMessage(err, "Couldn't discard the message."))
    });

  return (
    <>
      <Button
        type='button'
        variant='ghost'
        size='sm'
        className='h-7 px-2 text-xs'
        disabled={discard.isPending}
        onClick={() => setOpen(true)}
        data-testid={`apps-console-mail-held-${message.id}-discard`}
      >
        Discard
      </Button>
      <AlertDialog open={open} onOpenChange={setOpen}>
        <AlertDialogContent data-testid='apps-console-mail-discard-dialog'>
          <AlertDialogHeader>
            <AlertDialogTitle>Discard this message?</AlertDialogTitle>
            <AlertDialogDescription>
              “{message.subject || "(no subject)"}” from {message.from ?? "an unknown sender"} is
              deleted and cannot be brought back.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel data-testid='apps-console-mail-discard-cancel'>
              Keep
            </AlertDialogCancel>
            <AlertDialogAction onClick={confirm} data-testid='apps-console-mail-discard-confirm'>
              Discard
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
};
