import { toast } from "sonner";
import { Button } from "@/components/ui/shadcn/button";
import { useDownloadMailAttachment } from "@/hooks/api/customApps/useAppMailMessages";
import type { MailAttachment, MailMessageDetail } from "@/types/appMail";
import { formatBytes } from "../../../StorageTab/utils";
import { blockedReason, downloadRefusal } from "../mailModel";
import { Section } from "./Section";

/** The files that came with it: each can be saved, or says why it cannot. */
export const MessageAttachments = ({
  appId,
  environment,
  message
}: {
  appId: string;
  environment: string;
  message: MailMessageDetail;
}) =>
  message.attachments.length > 0 ? (
    <Section title='Files' id='files'>
      <ul className='divide-y divide-border/60'>
        {message.attachments.map((file) => (
          <AttachmentRow
            key={file.n}
            appId={appId}
            environment={environment}
            mailId={message.id}
            kept={message.kept}
            file={file}
          />
        ))}
      </ul>
    </Section>
  ) : null;

const AttachmentRow = ({
  appId,
  environment,
  mailId,
  kept,
  file
}: {
  appId: string;
  environment: string;
  mailId: string;
  kept: boolean;
  file: MailAttachment;
}) => {
  const download = useDownloadMailAttachment(appId, environment, mailId);
  const testId = `apps-console-mail-file-${file.n}`;
  const save = () =>
    download.mutate(file, {
      onError: (err) => toast.error(downloadRefusal(err))
    });
  return (
    <li className='flex min-h-8 items-center justify-between gap-3 py-1' data-testid={testId}>
      <div className='min-w-0'>
        <div className='break-words'>
          {file.name} <span className='text-muted-foreground'>{formatBytes(file.size)}</span>
        </div>
        {file.blocked ? (
          <div className='text-muted-foreground' data-testid={`${testId}-blocked`}>
            {blockedReason(file.blocked)}
          </div>
        ) : null}
      </div>
      {kept && !file.blocked ? (
        <Button
          type='button'
          variant='outline'
          size='sm'
          className='h-7 px-2 text-xs'
          disabled={download.isPending}
          onClick={save}
          aria-label={`Download ${file.name}`}
          data-testid={`${testId}-download`}
        >
          Download
        </Button>
      ) : null}
    </li>
  );
};
