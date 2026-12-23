import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import type { MailAllow, MailMessageDetail } from "@/types/appMail";
import { DiscardMailButton } from "../DiscardMailButton";
import { domainPattern } from "../mailModel";
import { type Asked, ReleaseConfirm } from "../ReleaseConfirm";
import { RunAgainButton } from "./RunAgainButton";

type Props = {
  appId: string;
  environment: string;
  receiver: string | null;
  message: MailMessageDetail;
  onClose: () => void;
};

const BAR = "flex flex-wrap items-center gap-2 border-t p-4";

/** What can be done with the message in the state it is in, always in sight. */
export const MessageActions = ({ onClose, ...props }: Props) => {
  const { state, kept } = props.message;
  if (state === "held") return <HeldActions {...props} onClose={onClose} />;
  if (state !== "failed" || !kept) return null;
  return (
    <div className={BAR}>
      <RunAgainButton {...props} />
    </div>
  );
};

const HeldActions = ({ onClose, ...props }: Props) => {
  const [asked, setAsked] = useState<Asked>({ open: false });
  const { from } = props.message;
  const domain = from && domainPattern(from)?.slice(2);
  const ask = (allow?: MailAllow) => () => setAsked({ open: true, allow });
  return (
    <div className={BAR}>
      <Button
        type='button'
        size='sm'
        className='h-7 px-2 text-xs'
        onClick={ask()}
        data-testid='apps-console-mail-release'
      >
        Release
      </Button>
      {from ? (
        <AllowButton onClick={ask("sender")} testId='apps-console-mail-release-allow-sender'>
          {`Release and always allow ${from}`}
        </AllowButton>
      ) : null}
      {domain ? (
        <AllowButton onClick={ask("domain")} testId='apps-console-mail-release-allow-domain'>
          {`Release and always allow everyone at ${domain}`}
        </AllowButton>
      ) : null}
      <DiscardMailButton
        appId={props.appId}
        environment={props.environment}
        message={props.message}
        onDiscarded={onClose}
      />
      <ReleaseConfirm
        {...props}
        asked={asked}
        onClose={() => setAsked((last) => ({ ...last, open: false }))}
      />
    </div>
  );
};

/** Wraps rather than cuts: the address on it is what the person agrees to. */
const AllowButton = ({
  onClick,
  testId,
  children
}: {
  onClick: () => void;
  testId: string;
  children: string;
}) => (
  <Button
    type='button'
    variant='outline'
    size='sm'
    className='h-auto min-h-7 max-w-full whitespace-normal break-all px-2 py-1 text-left text-xs'
    onClick={onClick}
    data-testid={testId}
  >
    {children}
  </Button>
);
