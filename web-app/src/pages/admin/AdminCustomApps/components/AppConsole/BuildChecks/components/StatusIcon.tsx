import {
  CheckCircleIcon,
  CircleDashedIcon,
  CircleNotchIcon,
  MinusCircleIcon,
  WarningIcon,
  XCircleIcon
} from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { checkStatus } from "../buildChecksModel";

/** A status as a glyph, so a column of rows (or a row of steps) reads at a glance
 *  before any word does. `data-glyph` names the glyph drawn, so a test can tell a check
 *  from a cross without knowing the icon library. */
export const StatusIcon = ({ status }: { status: string }) => {
  const tone = ADMIN_TONE[checkStatus(status).tone].text;
  const cls = cn("size-4 shrink-0", tone);
  switch (status) {
    case "passed":
      return <CheckCircleIcon className={cls} data-glyph='check-circle' aria-hidden />;
    case "failed":
      return <XCircleIcon className={cls} data-glyph='x-circle' aria-hidden />;
    case "error":
      return <WarningIcon className={cls} data-glyph='warning' aria-hidden />;
    case "running":
      return (
        <CircleNotchIcon
          className={cn(cls, "animate-spin motion-reduce:animate-none")}
          data-glyph='spinner'
          aria-hidden
        />
      );
    case "skipped":
      return <MinusCircleIcon className={cls} data-glyph='minus-circle' aria-hidden />;
    default:
      return <CircleDashedIcon className={cls} data-glyph='circle-dashed' aria-hidden />;
  }
};
