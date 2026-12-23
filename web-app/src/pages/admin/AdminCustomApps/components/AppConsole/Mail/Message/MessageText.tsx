import type { MailMessageDetail } from "@/types/appMail";
import { Section } from "./Section";

/** Why there is no text to show, or `null` when there is some. */
const missing = ({ state, kept, text }: MailMessageDetail): string | null => {
  if (state === "rejected") return "Not kept.";
  if (!kept) return "The message is no longer kept.";
  return text?.trim() ? null : "This message has no text.";
};

/**
 * What the message says, as plain text only. A stranger wrote it: never HTML, a frame, a
 * link or a picture, so opening a message cannot run, load or tell its sender anything.
 */
export const MessageText = ({ message }: { message: MailMessageDetail }) => {
  const none = missing(message);
  return (
    <Section title='Message' id='text'>
      {none ? (
        <p className='text-muted-foreground' data-testid='apps-console-mail-sheet-no-text'>
          {none}
        </p>
      ) : (
        <div
          className='whitespace-pre-wrap break-words border border-border-subtle bg-field p-3'
          data-testid='apps-console-mail-sheet-body'
        >
          {message.text}
        </div>
      )}
      {!none && message.text_cut ? (
        <p className='text-muted-foreground' data-testid='apps-console-mail-sheet-text-cut'>
          Only the start is shown.
        </p>
      ) : null}
    </Section>
  );
};
