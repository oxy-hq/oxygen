import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { TableCell, TableRow } from "@/components/ui/shadcn/table";
import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { AdminCount } from "@/pages/admin/components/AdminCount";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { MailMessage } from "@/types/appMail";
import { messageState, NO_SUBJECT } from "./mailModel";

const NAME = "block truncate";

/** One message. The sender and subject open it; a held one can also be ticked. */
export const MessageRow = ({
  message,
  selectable,
  selected,
  onSelect,
  onOpen
}: {
  message: MailMessage;
  /** Whether the table has a column of checkboxes. */
  selectable: boolean;
  selected: boolean;
  onSelect: (on: boolean) => void;
  onOpen: () => void;
}) => {
  const testId = `apps-console-mail-message-${message.id}`;
  const from = message.from ?? "No sender";
  const subject = message.subject || NO_SUBJECT;
  const state = messageState(message);

  return (
    <TableRow
      className='border-border-subtle align-top text-xs'
      data-testid={testId}
      data-mail-state={message.state}
    >
      {selectable ? (
        <TableCell className='py-2 align-top'>
          {message.state === "held" ? (
            <Checkbox
              checked={selected}
              onCheckedChange={(on) => onSelect(on === true)}
              aria-label={`Select '${subject}' from ${from}`}
              data-testid={`${testId}-select`}
            />
          ) : null}
        </TableCell>
      ) : null}
      {/* The one column that gives way: the console is narrow, and the rest must stay in sight. */}
      <TableCell className='w-full min-w-32 max-w-0 py-2'>
        <button
          type='button'
          onClick={onOpen}
          className='block w-full text-left hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring'
          data-testid={`${testId}-open`}
        >
          <span className={NAME} title={message.from ?? undefined}>
            {message.from_name || from}
          </span>
          <span className={cn(NAME, "text-muted-foreground")} title={message.subject}>
            {message.test ? "Test: " : null}
            {subject}
          </span>
        </button>
      </TableCell>
      <TableCell
        className='py-2 text-muted-foreground'
        title={new Date(message.received_at).toLocaleString()}
      >
        {timeAgo(message.received_at)}
      </TableCell>
      <TableCell className='py-2 text-right'>
        <AdminCount value={message.attachment_count} />
      </TableCell>
      <TableCell className='whitespace-normal py-2'>
        <div className='min-w-28 max-w-48'>
          <div className={ADMIN_TONE[state.tone].text}>{state.label}</div>
          {state.why ? <div className='text-muted-foreground'>{state.why}</div> : null}
        </div>
      </TableCell>
    </TableRow>
  );
};
