import { cn } from "@/libs/utils/cn";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { WorkerLiveness } from "@/pages/admin/components/workerLiveness";
import type { WorkerDto } from "@/services/api/internalJobs";
import { relativeTime } from "../../../utils";
import { shortWorker } from "../JobsConsole/tasksModel";
import { loadPercent, workerStatus } from "./workerFleetModel";

/**
 * One worker: its state word, role, version and host, how loaded it is against its own
 * capacity, and when it started and was last heard. The registry fields may all be absent
 * for a worker that predates it; each line then simply is not drawn.
 */
export const WorkerCard = ({
  worker: w,
  liveness
}: {
  worker: WorkerDto;
  /** The claim-age inference, shown only for a worker with no registry row. */
  liveness: WorkerLiveness;
}) => {
  const status = workerStatus(w, liveness);
  const tone = ADMIN_TONE[status.tone];
  const load = loadPercent(w);
  const facts = [w.role, w.version, w.host].filter(Boolean);
  return (
    <div
      className='flex flex-col gap-2 border border-border/60 bg-card p-3 text-xs'
      data-testid={`admin-internal-jobs-worker-${w.worker_id}`}
    >
      <div className='flex items-center justify-between gap-2'>
        <div className='flex min-w-0 items-center gap-2'>
          <span className={cn("size-2 shrink-0 rounded-full", tone.dot)} aria-hidden />
          <span className='truncate font-mono' title={w.worker_id}>
            {shortWorker(w.worker_id)}
          </span>
        </div>
        <span
          className={cn("shrink-0 font-semibold uppercase tracking-eyebrow", tone.text)}
          data-testid={`admin-internal-jobs-worker-state-${w.worker_id}`}
        >
          {status.label}
        </span>
      </div>
      {status.note ? <p className='text-muted-foreground'>{status.note}</p> : null}
      {facts.length > 0 ? (
        <p className='truncate text-muted-foreground' title={w.commit_sha ?? undefined}>
          {facts.join(" · ")}
        </p>
      ) : null}
      <div className='space-y-1'>
        <div className='flex items-center justify-between text-muted-foreground'>
          <span>In flight</span>
          <span className='tabular-nums'>
            <span className='font-medium text-foreground'>{w.inflight_count}</span>
            {w.max_inflight ? ` / ${w.max_inflight}` : null}
          </span>
        </div>
        {load !== null ? (
          <div className='h-1 w-full overflow-hidden rounded-full bg-muted'>
            <div
              className={cn("h-full rounded-full transition-[width]", tone.dot)}
              style={{ width: `${load}%` }}
              data-testid={`admin-internal-jobs-worker-load-${w.worker_id}`}
            />
          </div>
        ) : null}
      </div>
      <p className='text-muted-foreground tabular-nums'>
        {w.started_at ? `Started ${relativeTime(w.started_at)} · ` : ""}
        {w.last_seen_at
          ? `seen ${relativeTime(w.last_seen_at)}`
          : `last claim ${relativeTime(w.last_claim_at)}`}
      </p>
    </div>
  );
};
