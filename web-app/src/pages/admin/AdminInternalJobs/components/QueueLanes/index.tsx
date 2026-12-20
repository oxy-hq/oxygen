import { RowsIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { useLanes } from "@/hooks/api/internalJobs";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import type { Lane } from "@/services/api/internalJobs";
import { useLive } from "../../LiveContext";
import { isPausesHidden } from "../QueuePauses/pausesModel";
import { LaneLimitDialog } from "./LaneLimitDialog";
import { LaneRow } from "./LaneRow";

const HEADER = "font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow";

/**
 * Lanes: each kind of work belongs to a lane, and a lane can cap how many of its runs are
 * in flight. Directly under the queue pauses, which are the other thing that explains a
 * queue that is not moving. Platform-wide staff only: a bounded grant gets 404, and then
 * the control is absent rather than broken.
 */
export const QueueLanes = () => {
  const { paused } = useLive();
  const lanes = useLanes({ paused });
  if (lanes.isError && isPausesHidden(lanes.error)) return null;
  return (
    <section className='space-y-2' data-testid='admin-internal-jobs-lanes'>
      <h3 className='flex items-center gap-1.5 font-semibold text-md'>
        Lanes
        <AdminInfo>
          A lane groups kinds of work that need the same thing. A limit caps how many runs of a lane
          are in flight across every worker, and per workspace. A run over the limit waits in the
          queue and starts when a place frees. Runs already going are never stopped.
        </AdminInfo>
      </h3>
      <AdminAsync query={lanes} noun='lanes' rows={3}>
        {(data) => <LanesBody lanes={data.lanes} />}
      </AdminAsync>
    </section>
  );
};

const LanesBody = ({ lanes }: { lanes: Lane[] }) => {
  const [changing, setChanging] = useState<string | null>(null);
  // Read the lane from the polled list, so the dialog never shows a stale waiting count.
  const current = lanes.find((l) => l.lane === changing) ?? null;

  if (lanes.length === 0) {
    return (
      <AdminEmptyState
        icon={RowsIcon}
        size='inline'
        title='No lanes.'
        data-testid='admin-internal-jobs-lanes-empty'
      />
    );
  }
  return (
    <>
      <div
        className='grid grid-cols-[minmax(0,1fr)_repeat(4,auto)_auto] overflow-hidden border border-border/60 bg-card'
        data-testid='admin-internal-jobs-lanes-table'
      >
        <div className='col-span-full grid grid-cols-subgrid items-center gap-x-4 bg-muted/30 px-3 py-2'>
          <span className={HEADER}>Lane</span>
          <span className={HEADER}>In flight</span>
          <span className={HEADER}>Waiting</span>
          <span className={HEADER}>Oldest wait</span>
          <span className={HEADER}>Per workspace</span>
          <span aria-hidden />
        </div>
        <div className='col-span-full grid grid-cols-subgrid divide-y divide-border/50'>
          {lanes.map((lane) => (
            <LaneRow key={lane.lane} lane={lane} onChange={() => setChanging(lane.lane)} />
          ))}
        </div>
      </div>
      <LaneLimitDialog lane={current} onClose={() => setChanging(null)} />
    </>
  );
};
