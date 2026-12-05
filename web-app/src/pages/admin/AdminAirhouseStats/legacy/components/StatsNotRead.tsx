import { WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { StatsSource } from "@/services/api/airhouseStats";
import { ADMIN_TONE } from "../../../components/adminTone";

/**
 * A section whose read did not answer. Drawn where the table would be, so an
 * empty section is never mistaken for "nothing there": a history that was not
 * read is not a history with no runs.
 */
export const StatsNotRead = ({
  id,
  what,
  source
}: {
  id: string;
  what: string;
  source: StatsSource;
}) => (
  <div
    data-testid={`admin-airhouse-stats-${id}-not-read`}
    className={cn(
      "flex items-start gap-2 border border-status-warning/30 px-3 py-2.5 text-xs",
      ADMIN_TONE.warn.bg
    )}
  >
    <WarningIcon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE.warn.text)} />
    <span>
      <span className='font-medium'>{what} not read.</span>{" "}
      <span className='break-words text-muted-foreground'>{source.reason ?? "no answer"}</span>
    </span>
  </div>
);
