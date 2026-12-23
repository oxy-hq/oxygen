import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { timeAgo } from "@/libs/utils/date";
import type { HeldMail } from "@/types/appMail";
import { DiscardMailButton } from "./DiscardMailButton";
import { failedChecks, holdReason } from "./mailModel";
import { type Asked, ReleaseConfirm } from "./ReleaseConfirm";

const ACTION = "h-7 px-2 text-xs";
const filesLabel = (count: number) => (count === 1 ? "1 file" : `${count} files`);

export const HeldMailRow = ({
  appId,
  environment,
  receiver,
  message
}: {
  appId: string;
  environment: string;
  receiver: string | null;
  message: HeldMail;
}) => {
  const [asked, setAsked] = useState<Asked>({ open: false });
  const testId = `apps-console-mail-held-${message.id}`;
  const failed = failedChecks(message.verdicts);

  return (
    <TableRow className='border-border-subtle align-top text-xs' data-testid={testId}>
      {/* Three columns, not one per field: the console is narrow and the actions must
          never be scrolled out of sight. */}
      <TableCell className='w-full max-w-0 py-2'>
        <div className='truncate' title={message.from ?? undefined}>
          {message.from ?? "No sender"}
        </div>
        <div className='truncate text-muted-foreground' title={message.subject}>
          {message.subject || "(no subject)"}
        </div>
      </TableCell>
      <TableCell className='whitespace-nowrap py-2'>
        <div>{holdReason(message.reason)}</div>
        {failed ? (
          <div className='text-muted-foreground' data-testid={`${testId}-checks`}>
            {failed}
          </div>
        ) : null}
        <div
          className='text-muted-foreground'
          title={new Date(message.received_at).toLocaleString()}
        >
          {timeAgo(message.received_at)}
          {message.attachment_count > 0 ? ` · ${filesLabel(message.attachment_count)}` : null}
        </div>
      </TableCell>
      <TableCell className='py-2'>
        <div className='flex w-56 flex-col items-end gap-1'>
          <Button
            type='button'
            size='sm'
            className={ACTION}
            onClick={() => setAsked({ open: true })}
            data-testid={`${testId}-release`}
          >
            Release
          </Button>
          {message.from ? (
            <Button
              type='button'
              variant='outline'
              size='sm'
              className='h-auto min-h-7 max-w-full whitespace-normal break-words px-2 py-1 text-right text-xs'
              onClick={() => setAsked({ open: true, allow: "sender" })}
              data-testid={`${testId}-release-allow`}
            >
              Release and always allow {message.from}
            </Button>
          ) : null}
          <DiscardMailButton appId={appId} environment={environment} message={message} />
        </div>
        <ReleaseConfirm
          appId={appId}
          environment={environment}
          receiver={receiver}
          message={message}
          asked={asked}
          onClose={() => setAsked((last) => ({ ...last, open: false }))}
        />
      </TableCell>
    </TableRow>
  );
};
