import { CpuIcon, WarningIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useWorkers } from "@/hooks/api/internalJobs";
import { cn } from "@/libs/utils/cn";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { fleetLiveness } from "@/pages/admin/components/workerLiveness";
import type { WorkerDto } from "@/services/api/internalJobs";
import { useLive } from "../../LiveContext";
import { WorkerCard } from "./WorkerCard";
import { mixedVersions, splitFleet } from "./workerFleetModel";

/**
 * Worker fleet: one card per worker seen in the last 24 hours, read from the worker
 * registry (state, role, version, host, capacity). Live and lost workers come first;
 * the stopped ones wait behind a toggle. A worker with no registry row falls back to
 * the claim-age reading the console home uses.
 */
export const WorkerFleetPanel = () => {
  const { paused } = useLive();
  const workers = useWorkers({ paused });

  return (
    <section className='space-y-3' data-testid='admin-internal-jobs-worker-fleet'>
      <header className='flex items-baseline justify-between'>
        <h3 className='flex items-center gap-1.5 font-semibold text-md'>
          Worker fleet
          <AdminInfo>
            Each worker reports itself: live while it heartbeats, lost when it stops without a clean
            shutdown, stopped after one. A worker with no heartbeat data is read from how recently
            it claimed.
          </AdminInfo>
        </h3>
        {workers.data?.workers ? (
          <span className='font-medium text-muted-foreground text-xs tabular-nums'>
            {workers.data.workers.length} {workers.data.workers.length === 1 ? "worker" : "workers"}
          </span>
        ) : null}
      </header>

      <AdminAsync
        query={workers}
        noun='the worker fleet'
        skeleton={<Skeleton className='h-24 w-full' />}
        isEmpty={(d) => d.supported && d.workers.length === 0}
        empty={
          <AdminEmptyState
            icon={CpuIcon}
            title='No worker activity in the last 24h.'
            description='Either the queue has been idle, or no `oxy worker` process is connected.'
          />
        }
      >
        {(d) =>
          !d.supported ? (
            <AdminEmptyState
              icon={CpuIcon}
              title="Worker fleet info isn't available for this deployment."
              description='The backing column is not present on this schema.'
            />
          ) : (
            <WorkerGrid workers={d.workers} />
          )
        }
      </AdminAsync>
    </section>
  );
};

const WorkerGrid = ({ workers }: { workers: WorkerDto[] }) => {
  const [showStopped, setShowStopped] = useState(false);
  // Read across the fleet, so an earlier rollout's pod reads Retired as it does on the
  // console home; the card uses it only for a worker with no registry row.
  const liveness = fleetLiveness(workers);
  const { active, stopped } = splitFleet(workers);
  const versions = mixedVersions(workers);
  const shown = showStopped ? [...active, ...stopped] : active;

  return (
    <div className='space-y-2'>
      {versions.length > 0 ? (
        <p
          className={cn("flex items-center gap-1.5 text-xs", ADMIN_TONE.warn.text)}
          data-testid='admin-internal-jobs-worker-versions'
        >
          <WarningIcon className='size-3.5 shrink-0' />
          Mixed versions: a rollout is in progress or stuck ({versions.join(", ")})
        </p>
      ) : null}
      <div className='grid grid-cols-1 gap-2 md:grid-cols-2 xl:grid-cols-3'>
        {shown.map((w) => (
          <WorkerCard
            key={w.worker_id}
            worker={w}
            liveness={liveness.get(w.worker_id) ?? "stale"}
          />
        ))}
      </div>
      {stopped.length > 0 ? (
        <button
          type='button'
          onClick={() => setShowStopped((v) => !v)}
          className='text-muted-foreground text-xs hover:text-foreground'
          aria-expanded={showStopped}
          data-testid='admin-internal-jobs-worker-stopped-toggle'
        >
          {showStopped ? "Hide" : "Show"} {stopped.length} stopped in the last 24 h
        </button>
      ) : null}
    </div>
  );
};
