import { useState } from "react";
import { CopyButton } from "@/components/CopyBlock";
import { Button } from "@/components/ui/shadcn/button";
import { PRODUCTION } from "@/types/appEnvironments";
import type { MailInfo } from "@/types/appMail";
import { ConsolePanel } from "../../ConsolePanel";
import type { Scope } from "../pages/layout";
import { SendTestDialog } from "./SendTestDialog";

/** Where mail is sent, and a test message, which production refuses. */
export const MailAddressPanel = ({
  appId,
  environment,
  info,
  scope
}: {
  appId: string;
  environment: string;
  info: MailInfo;
  scope: Scope;
}) => {
  const [testing, setTesting] = useState(false);
  const canTest = environment !== PRODUCTION && !!info.function;
  return (
    <ConsolePanel
      id='mail-address'
      title='Address'
      scope={scope}
      actions={
        canTest ? (
          <Button
            type='button'
            variant='outline'
            size='sm'
            className='h-7 text-xs'
            onClick={() => setTesting(true)}
            data-testid='apps-console-mail-test'
          >
            Send a test
          </Button>
        ) : null
      }
    >
      {info.address ? (
        <div className='flex flex-wrap items-center gap-2'>
          <code className='break-all text-xs' data-testid='apps-console-mail-address'>
            {info.address}
          </code>
          <CopyButton text={info.address} label='Copy address' testId='apps-console-mail-copy' />
        </div>
      ) : (
        <p className='text-xs' data-testid='apps-console-mail-no-address'>
          This deployment does not receive mail yet.
        </p>
      )}
      <p className='mt-1 text-muted-foreground text-xs' data-testid='apps-console-mail-function'>
        {info.function
          ? `Mail here starts the ${info.function} function.`
          : "No function in this build receives mail."}
      </p>
      <SendTestDialog
        appId={appId}
        environment={environment}
        info={info}
        open={testing}
        onClose={() => setTesting(false)}
      />
    </ConsolePanel>
  );
};
