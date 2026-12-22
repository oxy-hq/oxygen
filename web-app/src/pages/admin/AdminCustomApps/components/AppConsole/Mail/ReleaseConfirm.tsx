import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { useReleaseMail } from "@/hooks/api/customApps/useAppMail";
import type { HeldMail, MailAllow } from "@/types/appMail";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { refusalMessage, releaseNote } from "./mailModel";

/**
 * The release last asked for. `open` is kept apart from what was asked, so the
 * words stay the same while the dialog animates out.
 */
export type Asked = { open: boolean; allow?: MailAllow };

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
  message: HeldMail;
  asked: Asked;
  onClose: () => void;
}) => {
  const release = useReleaseMail(appId, environment);
  const subject = message.subject || "(no subject)";
  const where = environmentLabel(environment);
  const { allow } = asked;
  const confirm = () =>
    release.mutate(
      { mailId: message.id, allow },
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
        allow
          ? `Deliver '${subject}' and always allow ${message.from} in ${where}?`
          : `Deliver '${subject}' to ${receiver ?? "the app"} in ${where}?`
      }
      confirmLabel={allow ? "Release and allow" : "Release"}
      isPending={release.isPending}
      onConfirm={confirm}
      testId='apps-console-mail-release-dialog'
    >
      <p>
        {allow
          ? `Later mail from this sender starts ${receiver ?? "the function"} without being held.`
          : "The function runs with this message."}
      </p>
    </ConfirmDialog>
  );
};
