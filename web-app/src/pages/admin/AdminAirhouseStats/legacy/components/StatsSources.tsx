import { WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { StatsSources as Sources } from "@/services/api/airhouseStats";
import { ADMIN_TONE } from "../../../components/adminTone";
import { sourceNotices } from "../statsModel";

/**
 * The reads that did not answer, each with Airhouse's own reason. Their numbers
 * are dashes on the page, not zeros; this says why.
 */
export const StatsSources = ({ sources }: { sources: Sources }) => {
  const notices = sourceNotices(sources);
  if (notices.length === 0) return null;
  return (
    <ul
      data-testid='admin-airhouse-stats-sources'
      className={cn(
        "space-y-1 border border-status-warning/30 px-3 py-2 text-xs",
        ADMIN_TONE.warn.bg
      )}
    >
      {notices.map((notice) => (
        <li
          key={notice.id}
          data-testid={`admin-airhouse-stats-source-${notice.id}`}
          className='flex items-start gap-2'
        >
          <WarningIcon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE.warn.text)} />
          <span>
            <span className='font-medium'>{notice.label} not read.</span>{" "}
            <span className='break-words text-muted-foreground'>{notice.reason}</span>
          </span>
        </li>
      ))}
    </ul>
  );
};
