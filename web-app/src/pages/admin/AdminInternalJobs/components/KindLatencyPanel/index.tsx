import { StackIcon } from "@phosphor-icons/react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useLatency } from "@/hooks/api/internalJobs";
import { cn } from "@/libs/utils/cn";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminCount } from "@/pages/admin/components/AdminCount";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { KindLatency } from "@/services/api/internalJobs";
import { useLive } from "../../LiveContext";
import { formatDurationSecs } from "../JobsConsole/tasksModel";
import { percentileLabel, sortKinds } from "./kindLatencyModel";

const HOURS = 24;

/** One grid: the header and every row are subgrid children, so the columns line up. */
const GRID = "grid grid-cols-[minmax(0,1fr)_repeat(9,auto)] gap-x-4";
const HEAD = "font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow";
const NUM = "text-right tabular-nums";

const COLUMNS = [
  "Waiting",
  "Running",
  "Oldest waiting",
  "Started",
  "Wait p50",
  "Wait p95",
  "Run p50",
  "Run p95",
  "Failed"
] as const;

/**
 * Work by kind: where tasks are waiting and where they are slow, one row per kind of
 * work, the kind that has waited longest first. Waiting, running and the oldest wait are
 * now; the rest cover the last 24 hours.
 */
export const KindLatencyPanel = () => {
  const { paused } = useLive();
  const latency = useLatency(HOURS, { paused });
  return (
    <section className='space-y-2' data-testid='admin-internal-jobs-kinds'>
      <h3 className='flex items-center gap-1.5 font-semibold text-md'>
        Work by kind
        <AdminInfo>
          Waiting, running and oldest waiting are right now. The rest cover the last {HOURS} hours,
          read from each task&rsquo;s history: wait is the time from becoming claimable to being
          claimed, run is claim to end. Failed counts claims that ended failed or dead-lettered.
        </AdminInfo>
      </h3>
      <AdminAsync
        query={latency}
        noun='work by kind'
        skeleton={<Skeleton className='h-24 w-full' />}
        isEmpty={(d) => d.kinds.length === 0}
        empty={
          <AdminEmptyState
            icon={StackIcon}
            size='inline'
            title='No work in the last 24 hours.'
            data-testid='admin-internal-jobs-kinds-empty'
          />
        }
      >
        {(d) => <KindTable kinds={sortKinds(d.kinds)} />}
      </AdminAsync>
    </section>
  );
};

const KindTable = ({ kinds }: { kinds: KindLatency[] }) => (
  <div
    className={cn(GRID, "overflow-x-auto border border-border/60 bg-card")}
    data-testid='admin-internal-jobs-kinds-table'
  >
    <div className='col-span-full grid grid-cols-subgrid items-center border-border/60 border-b bg-muted/30 px-3 py-2'>
      <span className={HEAD}>Kind</span>
      {COLUMNS.map((c) => (
        <span key={c} className={cn(HEAD, "text-right")}>
          {c}
        </span>
      ))}
    </div>
    <div className='col-span-full grid grid-cols-subgrid divide-y divide-border/50'>
      {kinds.map((k) => (
        <KindRow key={k.kind} row={k} />
      ))}
    </div>
  </div>
);

const KindRow = ({ row: k }: { row: KindLatency }) => (
  <div
    className='col-span-full grid grid-cols-subgrid items-center px-3 py-1.5 text-xs'
    data-testid={`admin-internal-jobs-kinds-row-${k.kind}`}
  >
    <span className='truncate font-mono'>{k.kind}</span>
    <AdminCount className={NUM} value={k.queued} />
    <AdminCount className={NUM} value={k.running} />
    <span className={cn(NUM, k.oldest_queued_secs === null && "text-subtle-foreground")}>
      {formatDurationSecs(k.oldest_queued_secs)}
    </span>
    <AdminCount className={NUM} value={k.started} />
    <span className={cn(NUM, "text-muted-foreground")}>{percentileLabel(k.wait_p50_ms)}</span>
    <span className={cn(NUM, "text-muted-foreground")}>{percentileLabel(k.wait_p95_ms)}</span>
    <span className={cn(NUM, "text-muted-foreground")}>{percentileLabel(k.run_p50_ms)}</span>
    <span className={cn(NUM, "text-muted-foreground")}>{percentileLabel(k.run_p95_ms)}</span>
    <AdminCount
      className={cn(NUM, k.failed > 0 && ADMIN_TONE.danger.text)}
      value={k.failed}
      data-testid={`admin-internal-jobs-kinds-failed-${k.kind}`}
    />
  </div>
);
