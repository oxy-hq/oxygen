import { useState } from "react";
import { toast } from "sonner";
import { ConfirmDialog } from "@/components/settings/SettingsDialog/sections/organization/ApiAccess/shared/ConfirmDialog";
import { Button } from "@/components/ui/shadcn/button";
import { useRemoveSender } from "@/hooks/api/customApps/useAppMail";
import { useAdminAppOrgs } from "@/hooks/api/customApps/useCustomApps";
import type { MailInfo, MailSender } from "@/types/appMail";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { ConsolePanel } from "../../ConsolePanel";
import type { Scope } from "../pages/layout";
import { AllowSenderForm } from "./AllowSenderForm";
import { refusalMessage } from "./mailModel";

const ROW = "flex min-h-8 items-center justify-between gap-3 py-1 text-xs";

/** Who may start the function by mail: members, the manifest's list, the added ones. */
export const MailSendersPanel = ({
  app,
  environment,
  scope,
  info
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
  info: MailInfo;
}) => {
  const orgs = useAdminAppOrgs();
  const orgName = orgs.data?.find((o) => o.org_slug === app.org_slug)?.org_name ?? app.org_slug;

  return (
    <ConsolePanel id='mail-senders' title='Who can send' scope={scope}>
      <ul className='divide-y divide-border/60'>
        <li className={ROW} data-testid='apps-console-mail-members'>
          Members of {orgName}
        </li>
        {info.allow_from.map((pattern) => (
          <li key={pattern} className={ROW} data-testid='apps-console-mail-manifest-sender'>
            <span className='break-all font-mono'>{pattern}</span>
            <span className='shrink-0 text-muted-foreground'>from the app's code</span>
          </li>
        ))}
        {info.added_senders.map((sender) => (
          <AddedSender key={sender.id} app={app} environment={environment} sender={sender} />
        ))}
      </ul>
      <AllowSenderForm appId={app.id} environment={environment} receiver={info.function} />
    </ConsolePanel>
  );
};

const AddedSender = ({
  app,
  environment,
  sender
}: {
  app: CustomApp;
  environment: string;
  sender: MailSender;
}) => {
  const remove = useRemoveSender(app.id, environment);
  const [asked, setAsked] = useState(false);
  const where = environmentLabel(environment);
  const confirm = () =>
    remove.mutate(sender.id, {
      onSuccess: () => setAsked(false),
      onError: (err) => toast.error(refusalMessage(err, "Couldn't remove the sender."))
    });
  return (
    <li className={ROW} data-testid={`apps-console-mail-sender-${sender.id}`}>
      <span className='break-all font-mono'>{sender.pattern}</span>
      <Button
        type='button'
        variant='ghost'
        size='sm'
        className='h-7 px-2 text-xs'
        onClick={() => setAsked(true)}
        data-testid={`apps-console-mail-sender-${sender.id}-remove`}
      >
        Remove
      </Button>
      <ConfirmDialog
        open={asked}
        onOpenChange={setAsked}
        title={`Stop allowing ${sender.pattern}?`}
        confirmLabel='Remove'
        destructive
        isPending={remove.isPending}
        onConfirm={confirm}
        testId='apps-console-mail-remove-dialog'
      >
        <p>Mail that only this entry let in is held again in {where}.</p>
      </ConfirmDialog>
    </li>
  );
};
