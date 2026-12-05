import { WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { MonitorSource } from "@/services/api/airhouseMonitor";
import { ADMIN_TONE } from "../../components/adminTone";
import { sourceReason } from "../format";

/**
 * A section whose read did not answer, drawn where its content would be. An empty
 * table or a chart of zeros would say nothing happened; this says it was not read,
 * and why.
 */
export const SourceNotRead = ({
  id,
  what,
  source
}: {
  /** Keys the test id. */
  id: string;
  /** What was not read, as a noun phrase: "Last hour", "Write locks". */
  what: string;
  source: MonitorSource;
}) => (
  <div
    data-testid={`admin-airhouse-monitor-${id}-not-read`}
    className={cn(
      "flex items-start gap-2 border border-status-warning/30 px-3 py-2.5 text-xs",
      ADMIN_TONE.warn.bg
    )}
  >
    <WarningIcon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE.warn.text)} />
    <span>
      <span className='font-medium'>{what} not read.</span>{" "}
      <span className='break-words text-muted-foreground'>{sourceReason(source)}</span>
    </span>
  </div>
);
