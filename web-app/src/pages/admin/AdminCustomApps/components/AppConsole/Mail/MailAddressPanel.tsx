import { CopyButton } from "@/components/CopyBlock";
import type { MailInfo } from "@/types/appMail";
import { ConsolePanel } from "../../ConsolePanel";
import type { Scope } from "../pages/layout";

export const MailAddressPanel = ({ info, scope }: { info: MailInfo; scope: Scope }) => (
  <ConsolePanel id='mail-address' title='Address' scope={scope}>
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
  </ConsolePanel>
);
