import { useAppMail } from "@/hooks/api/customApps/useAppMail";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { CustomApp } from "@/types/apps";
import type { Scope } from "../pages/layout";
import { MailAddressPanel } from "./MailAddressPanel";
import { MailCountsStrip } from "./MailCountsStrip";
import { MailSendersPanel } from "./MailSendersPanel";
import { MessagesPanel } from "./MessagesPanel";

/**
 * An app's inbound mail in the console's environment: the address, how much came in,
 * every message with what became of it, and who can send.
 */
export const MailPage = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const mail = useAppMail(app.id, environment);
  return (
    <div className='flex flex-col gap-3' data-testid='apps-console-page-mail'>
      <AdminAsync query={mail} noun="this app's mail" rows={2}>
        {(info) => (
          <MailAddressPanel appId={app.id} environment={environment} info={info} scope={scope} />
        )}
      </AdminAsync>
      <MailCountsStrip appId={app.id} environment={environment} />
      <MessagesPanel
        appId={app.id}
        environment={environment}
        receiver={mail.data?.function ?? null}
        scope={scope}
      />
      {mail.data ? (
        <MailSendersPanel app={app} environment={environment} scope={scope} info={mail.data} />
      ) : null}
    </div>
  );
};
