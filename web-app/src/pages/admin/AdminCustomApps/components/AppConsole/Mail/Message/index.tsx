import { useState } from "react";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle
} from "@/components/ui/shadcn/sheet";
import { useMailMessage } from "@/hooks/api/customApps/useAppMailMessages";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { messageState, NO_SUBJECT, refusalMessage } from "../mailModel";
import { MessageActions } from "./MessageActions";
import { MessageAttachments } from "./MessageAttachments";
import { MessageFacts } from "./MessageFacts";
import { MessageRuns } from "./MessageRuns";
import { MessageText } from "./MessageText";

type Opened = { appId: string; environment: string; receiver: string | null };

/** One message, from the right: what it says, what became of it, and what can be done. */
export const MessageSheet = ({
  messageId,
  onClose,
  ...opened
}: Opened & { messageId: string | null; onClose: () => void }) => {
  // The last one stays while the sheet slides out.
  const [shown, setShown] = useState(messageId);
  if (messageId && messageId !== shown) setShown(messageId);
  return (
    <Sheet open={!!messageId} onOpenChange={(open) => !open && onClose()}>
      <SheetContent className='w-full gap-0 sm:max-w-xl' data-testid='apps-console-mail-sheet'>
        {shown ? <OpenMessage key={shown} {...opened} id={shown} onClose={onClose} /> : null}
      </SheetContent>
    </Sheet>
  );
};

const OpenMessage = ({
  id,
  onClose,
  appId,
  environment,
  receiver
}: Opened & { id: string; onClose: () => void }) => {
  const query = useMailMessage(appId, environment, id);
  const message = query.data;
  const state = message && messageState(message);
  const waiting = query.isError ? "Not opened" : "Opening…";
  return (
    <>
      <SheetHeader className='border-b'>
        <SheetTitle
          className='break-words pr-6 text-md'
          data-testid='apps-console-mail-sheet-subject'
        >
          {message ? message.subject || NO_SUBJECT : "Message"}
        </SheetTitle>
        <SheetDescription className='text-xs' data-testid='apps-console-mail-sheet-state'>
          {state ? [state.label, state.why].filter(Boolean).join(": ") : waiting}
        </SheetDescription>
      </SheetHeader>
      <div className='flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4 text-xs'>
        <AdminAsync
          query={{ ...query, error: refusalMessage(query.error, "") }}
          noun='the message'
          rows={4}
        >
          {(loaded) => (
            <>
              <MessageFacts message={loaded} />
              <MessageText message={loaded} />
              <MessageAttachments appId={appId} environment={environment} message={loaded} />
              <MessageRuns message={loaded} />
            </>
          )}
        </AdminAsync>
      </div>
      {message ? (
        <MessageActions
          appId={appId}
          environment={environment}
          receiver={message.function ?? receiver}
          message={message}
          onClose={onClose}
        />
      ) : null}
    </>
  );
};
