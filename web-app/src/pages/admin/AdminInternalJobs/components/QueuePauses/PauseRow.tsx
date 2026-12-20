import { PauseIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { cn } from "@/libs/utils/cn";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { QueuePause } from "@/services/api/internalJobs";
import { relativeTime } from "../../../utils";
import { heldLabel, liftsIn, pauseTitle } from "./pausesModel";

/** One active pause, in the warn tone: what is held, why, by whom, when it lifts. */
export const PauseRow = ({ pause, onResume }: { pause: QueuePause; onResume: () => void }) => (
  <div
    className={cn(
      "flex flex-wrap items-center justify-between gap-3 border px-3 py-2 text-xs",
      ADMIN_TONE.warn.bg,
      "border-status-warning/30"
    )}
    data-testid={`admin-internal-jobs-pause-${pause.id}`}
  >
    <div className='flex min-w-0 items-start gap-2'>
      <PauseIcon className={cn("mt-0.5 size-3.5 shrink-0", ADMIN_TONE.warn.text)} />
      <div className='min-w-0 space-y-0.5'>
        <div className='flex flex-wrap items-baseline gap-x-3 gap-y-0.5'>
          <span className={cn("font-semibold", ADMIN_TONE.warn.text)}>{pauseTitle(pause)}</span>
          <span className='tabular-nums' data-testid={`admin-internal-jobs-pause-held-${pause.id}`}>
            {heldLabel(pause.held_runs)}
          </span>
          <span className='text-muted-foreground tabular-nums'>{liftsIn(pause.expires_at)}</span>
        </div>
        <p className='whitespace-pre-wrap break-words'>{pause.reason}</p>
        <p className='text-muted-foreground'>
          {pause.paused_by} · {relativeTime(pause.paused_at)}
        </p>
      </div>
    </div>
    <Button
      size='sm'
      variant='outline'
      onClick={onResume}
      data-testid={`admin-internal-jobs-pause-resume-${pause.id}`}
    >
      Resume…
    </Button>
  </div>
);
