import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle
} from "@/components/ui/shadcn/dialog";
import type { MailAnswer, MailInfo } from "@/types/appMail";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { deliveryNote } from "./mailModel";
import { SendTestForm } from "./SendTestForm";
import { useMailView } from "./useMailView";

/** Write a message, send it to the app, then read what became of it. */
export const SendTestDialog = ({
  appId,
  environment,
  info,
  open,
  onClose
}: {
  appId: string;
  environment: string;
  info: MailInfo;
  open: boolean;
  onClose: () => void;
}) => (
  <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
    <DialogContent data-testid='apps-console-mail-test-dialog'>
      <DialogHeader>
        <DialogTitle className='text-base'>Send a test</DialogTitle>
        <DialogDescription className='text-xs'>
          Goes straight to the app in {environmentLabel(environment)}. No real email is sent.
        </DialogDescription>
      </DialogHeader>
      {/* Mounted with the dialog, so every opening starts on an empty form. */}
      <SendTest appId={appId} environment={environment} info={info} onClose={onClose} />
    </DialogContent>
  </Dialog>
);

const SendTest = ({
  appId,
  environment,
  info,
  onClose
}: {
  appId: string;
  environment: string;
  info: MailInfo;
  onClose: () => void;
}) => {
  const [answer, setAnswer] = useState<MailAnswer | null>(null);
  const { openMessage } = useMailView();
  if (!answer) {
    return (
      <SendTestForm
        appId={appId}
        environment={environment}
        address={info.address}
        onSent={setAnswer}
      />
    );
  }
  const { id } = answer;
  const show = () => {
    onClose();
    if (id) openMessage(id);
  };
  return (
    <>
      <p role='status' className='text-xs' data-testid='apps-console-mail-test-result'>
        {deliveryNote(answer, info.function)}
      </p>
      <DialogFooter>
        {id ? (
          <Button
            type='button'
            variant='outline'
            size='sm'
            onClick={show}
            data-testid='apps-console-mail-test-open'
          >
            Open the message
          </Button>
        ) : null}
        <Button type='button' size='sm' onClick={onClose} data-testid='apps-console-mail-test-done'>
          Done
        </Button>
      </DialogFooter>
    </>
  );
};
