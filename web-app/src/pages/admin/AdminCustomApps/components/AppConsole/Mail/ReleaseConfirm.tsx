import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { useReleaseMail } from "@/hooks/api/customApps/useAppMail";
import type { MailAllow, MailMessage } from "@/types/appMail";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { domainPattern, NO_SUBJECT, refusalMessage, releaseNote } from "./mailModel";
import { SenderWarning } from "./SenderWarning";

/**
 * The release last asked for. `open` is kept apart from what was asked, so the
 * words stay the same while the dialog animates out.
 */
export type Asked = { open: boolean; allow?: MailAllow };

/** Who a release would also allow: how to say it, and the pattern the list gets. */
const allowed = (from: string | null, allow: MailAllow | undefined) => {
  if (!from || !allow) return null;
  if (allow === "sender") return { who: from, pattern: from };
  const pattern = domainPattern(from);
  return pattern && { who: `everyone at ${pattern.slice(2)}`, pattern };
};

/** The confirm before a held message is delivered, naming what changes. */
export const ReleaseConfirm = ({
  appId,
  environment,
  receiver,
  message,
  asked,
  onClose
}: {
  appId: string;
  environment: string;
  /** The function that takes the mail, when the build names one. */
  receiver: string | null;
  message: Pick<MailMessage, "id" | "from" | "subject">;
  asked: Asked;
  onClose: () => void;
}) => {
  const release = useReleaseMail(appId, environment);
  const subject = message.subject || NO_SUBJECT;
  const where = environmentLabel(environment);
  const also = allowed(message.from, asked.allow);
  const confirm = () =>
    release.mutate(
      { mailId: message.id, allow: asked.allow },
      {
        onSuccess: (answer) => {
          const note = releaseNote(answer);
          (note.released ? toast.success : toast.info)(note.text);
          onClose();
        },
        onError: (err) => toast.error(refusalMessage(err, "Couldn't release the message."))
      }
    );

  return (
    <ConfirmDialog
      open={asked.open}
      onOpenChange={(open) => !open && onClose()}
      title={
        also
          ? `Deliver '${subject}' and always allow ${also.who} in ${where}?`
          : `Deliver '${subject}' to ${receiver ?? "the app"} in ${where}?`
      }
      confirmLabel={also ? "Release and allow" : "Release"}
      isPending={release.isPending}
      onConfirm={confirm}
      testId='apps-console-mail-release-dialog'
    >
      <p>
        {also
          ? `Later mail from ${also.who} starts ${receiver ?? "the function"} without being held.`
          : "The function runs with this message."}
      </p>
      <SenderWarning
        appId={appId}
        environment={environment}
        pattern={asked.open && also ? also.pattern : null}
      />
    </ConfirmDialog>
  );
};
