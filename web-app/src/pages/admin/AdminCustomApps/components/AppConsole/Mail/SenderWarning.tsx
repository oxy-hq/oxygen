import { useSenderCheck } from "@/hooks/api/customApps/useAppMailMessages";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";

/**
 * What to know before always allowing `pattern`, inside the confirm that allows it. It
 * never stops the person: a check that fails says nothing.
 */
export const SenderWarning = ({
  appId,
  environment,
  pattern
}: {
  appId: string;
  environment: string;
  /** `null` while nothing is about to be allowed. */
  pattern: string | null;
}) => {
  const check = useSenderCheck(appId, environment, pattern);
  if (check.isFetching) return <p>Checking this sender…</p>;
  const warning = check.data?.warning;
  if (!warning) return null;
  return (
    <p
      role='alert'
      className={cn("p-2", ADMIN_TONE.warn.bg, ADMIN_TONE.warn.text)}
      data-testid='apps-console-mail-sender-warning'
    >
      {warning.message}
    </p>
  );
};
