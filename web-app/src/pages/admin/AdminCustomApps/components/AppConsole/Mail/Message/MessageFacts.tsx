import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { MailMessageDetail } from "@/types/appMail";
import { mailChecks } from "../mailModel";
import { Fact, Section } from "./Section";

const sender = ({ from, from_name }: MailMessageDetail): string => {
  if (!from) return "No sender";
  return from_name ? `${from_name} <${from}>` : from;
};

/** Who sent it, to whom, when, and how the checks went. */
export const MessageFacts = ({ message }: { message: MailMessageDetail }) => (
  <>
    <dl className='grid grid-cols-[auto_1fr] gap-x-4 gap-y-1'>
      <Fact label='From' testId='apps-console-mail-sheet-from'>
        {sender(message)}
      </Fact>
      <Fact label='To' testId='apps-console-mail-sheet-to'>
        {message.to}
      </Fact>
      <Fact label='When' testId='apps-console-mail-sheet-when'>
        {new Date(message.received_at).toLocaleString()} ({timeAgo(message.received_at)})
      </Fact>
      {message.test ? (
        <Fact label='Sent as' testId='apps-console-mail-sheet-test'>
          A test, from this page or the command line
        </Fact>
      ) : null}
    </dl>
    <Section title='Checks' id='checks'>
      <ul className='flex flex-wrap gap-x-4 gap-y-1'>
        {mailChecks(message.verdicts).map(({ id, label, result, bad }) => (
          <li key={id} data-testid={`apps-console-mail-sheet-check-${id}`}>
            <span className='text-muted-foreground'>{label}</span>{" "}
            <span className={cn(bad && ADMIN_TONE.warn.text)}>{result}</span>
          </li>
        ))}
      </ul>
    </Section>
  </>
);
