import { cn } from "@/libs/shadcn/utils";
import { timeAgo } from "@/libs/utils/date";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { MailMessageDetail, MailRun } from "@/types/appMail";
import { describeRun } from "./runModel";
import { Section } from "./Section";

/** What the function did with it, newest run first, each error in full. */
export const MessageRuns = ({ message }: { message: MailMessageDetail }) =>
  message.runs.length > 0 ? (
    <Section title={`What ${message.function ?? "the function"} did`} id='runs'>
      <ol className='flex flex-col gap-3'>
        {message.runs.map((run) => (
          <Run key={run.run_id} run={run} />
        ))}
      </ol>
    </Section>
  ) : null;

const Run = ({ run }: { run: MailRun }) => {
  const { status, tries, bad, errorLabel } = describeRun(run);
  const testId = `apps-console-mail-run-${run.run_id}`;
  return (
    <li className='flex flex-col gap-1' data-testid={testId}>
      <div className='flex flex-wrap gap-x-2'>
        <span className={cn(bad && ADMIN_TONE.danger.text)} data-testid={`${testId}-status`}>
          {status}
        </span>
        <span className='text-muted-foreground' title={new Date(run.started_at).toLocaleString()}>
          {[tries, timeAgo(run.started_at)].filter(Boolean).join(" · ")}
        </span>
      </div>
      {errorLabel ? <p className='text-muted-foreground'>{errorLabel}</p> : null}
      {run.error ? (
        <pre
          className='whitespace-pre-wrap break-words border border-border-subtle bg-field p-2 font-mono text-xs'
          data-testid={`${testId}-error`}
        >
          {run.error}
        </pre>
      ) : null}
    </li>
  );
};
