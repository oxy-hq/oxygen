import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/utils/cn";
import { AdminCount } from "@/pages/admin/components/AdminCount";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { Lane } from "@/services/api/internalJobs";
import { formatDurationSecs } from "../JobsConsole/tasksModel";
import { inFlightLabel, kindsLabel, laneState, perWorkspaceLabel } from "./lanesModel";

/**
 * One lane, a subgrid child of the table's one grid, so its columns are the header's.
 * It states; "Change…" is the only way in to a write.
 */
export const LaneRow = ({ lane, onChange }: { lane: Lane; onChange: () => void }) => {
  const state = laneState(lane);
  const kinds = kindsLabel(lane);
  return (
    <div
      className='col-span-full grid grid-cols-subgrid items-center gap-x-4 px-3 py-2 text-xs'
      data-testid={`admin-internal-jobs-lane-${lane.lane}`}
    >
      <div className='min-w-0'>
        <span className='font-medium'>{lane.lane}</span>
        {kinds ? <span className='ml-2 break-words text-subtle-foreground'>{kinds}</span> : null}
      </div>
      <span
        className={cn(
          "tabular-nums",
          (state === "full" || state === "closed") && ADMIN_TONE.warn.text
        )}
        data-testid={`admin-internal-jobs-lane-inflight-${lane.lane}`}
      >
        {inFlightLabel(lane)}
        {state === "full" ? " full" : null}
        {state === "closed" ? " closed" : null}
      </span>
      <AdminCount
        value={lane.waiting}
        data-testid={`admin-internal-jobs-lane-waiting-${lane.lane}`}
      />
      <span
        className='tabular-nums text-muted-foreground'
        data-testid={`admin-internal-jobs-lane-oldest-${lane.lane}`}
      >
        {lane.waiting > 0 ? formatDurationSecs(lane.oldest_wait_secs) : "—"}
      </span>
      <span
        className='tabular-nums text-muted-foreground'
        data-testid={`admin-internal-jobs-lane-per-workspace-${lane.lane}`}
      >
        {perWorkspaceLabel(lane)}
      </span>
      <Button
        size='sm'
        variant='outline'
        onClick={onChange}
        data-testid={`admin-internal-jobs-lane-change-${lane.lane}`}
      >
        Change…
      </Button>
    </div>
  );
};
