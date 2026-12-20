import { cn } from "@/libs/utils/cn";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { LatencyResponse } from "@/services/api/internalJobs";
import { formatDurationMs, formatDurationSecs, oldestWaitingTone } from "./JobsConsole/tasksModel";

/**
 * The two ribbon cells the latency reading adds: how long the oldest claimable task has
 * waited, and the 95th-percentile wait over the window. `latency` is `null` while it has
 * not answered (or failed): both read as a dash, never as 0, and the rest of the ribbon
 * stands on its own.
 */
export const LatencyCells = ({ latency }: { latency: LatencyResponse | null }) => {
  const oldest = latency?.oldest_queued_secs ?? null;
  const p95 = latency?.wait_p95_ms ?? null;
  const tone = oldestWaitingTone(oldest);
  return (
    <>
      <Cell
        id='oldest-waiting'
        label='Oldest waiting'
        value={formatDurationSecs(oldest)}
        valueClass={tone ? ADMIN_TONE[tone].text : undefined}
        caption='now'
        info='How long the longest-waiting task that is claimable now has been waiting. Warns from 1 minute, alarms from 5.'
      />
      <Cell
        id='wait-p95'
        label={`Wait p95 · ${latency?.hours ?? 24}h`}
        value={p95 === null ? "—" : formatDurationMs(p95)}
        caption='claimable → started'
        info='95 in 100 tasks started within this long of becoming claimable, over the window.'
      />
    </>
  );
};

const Cell = ({
  id,
  label,
  value,
  valueClass,
  caption,
  info
}: {
  id: string;
  label: string;
  value: string;
  valueClass?: string;
  caption: string;
  info: string;
}) => (
  <div
    className='flex min-w-20 flex-col justify-center bg-card px-4 py-2'
    data-testid={`admin-internal-jobs-ribbon-${id}`}
  >
    <span className='flex items-center gap-1 font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
      {label}
      <AdminInfo>{info}</AdminInfo>
    </span>
    <span
      className={cn("font-semibold text-md tabular-nums tracking-tight", valueClass)}
      data-testid={`admin-internal-jobs-ribbon-${id}-value`}
    >
      {value}
    </span>
    <span className='text-muted-foreground text-xs tabular-nums'>{caption}</span>
  </div>
);
