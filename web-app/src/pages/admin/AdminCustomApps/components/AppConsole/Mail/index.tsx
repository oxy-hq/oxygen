import { useAppMail } from "@/hooks/api/customApps/useAppMail";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { CustomApp } from "@/types/apps";
import type { Scope } from "../pages/layout";
import { HeldMailPanel } from "./HeldMailPanel";
import { MailAddressPanel } from "./MailAddressPanel";
import { MailSendersPanel } from "./MailSendersPanel";

/**
 * An app's inbound mail in the console's environment: the address, who can send
 * to it, and the messages held for a person.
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
      <AdminAsync query={mail} noun="this app's mail" rows={3}>
        {(info) => (
          <>
            <MailAddressPanel info={info} scope={scope} />
            <MailSendersPanel app={app} environment={environment} scope={scope} info={info} />
          </>
        )}
      </AdminAsync>
      <HeldMailPanel app={app} environment={environment} scope={scope} />
    </div>
  );
};
