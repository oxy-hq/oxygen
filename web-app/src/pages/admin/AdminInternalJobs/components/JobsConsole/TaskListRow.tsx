import {
  ArrowCounterClockwiseIcon,
  CaretDownIcon,
  CaretRightIcon,
  CircleNotchIcon,
  PauseIcon,
  StopIcon,
  TrashIcon
} from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { cn } from "@/libs/utils/cn";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { TaskRow } from "@/services/api/internalJobs";
import { relativeTime } from "../../../utils";
import { JobDebugPanel } from "./JobDebugPanel";
import { statusTone } from "./statusTone";
import { TaskTimeline } from "./TaskTimeline";
import {
  attemptsLabel,
  formatClock,
  shortId,
  shortWorker,
  statusLabel,
  taskActions,
  taskKind,
  tenantName,
  waitsUntil
} from "./tasksModel";

/**
 * The columns every row and the header share. The list is one grid container and the
 * header and rows are `grid-cols-subgrid` children of it, so a column is a column: per-row
 * grids size their `auto` tracks from their own cells and drift apart.
 */
export const TASK_GRID =
  "grid grid-cols-[auto_auto_auto_minmax(0,1fr)_auto_auto_auto_auto] items-center gap-x-3";

export interface TaskRowProps {
  row: TaskRow;
  selected: boolean;
  expanded: boolean;
  onToggleSelect: () => void;
  onToggleExpand: () => void;
  onStop: () => void;
  onRetry: () => void;
  onDelete: () => void;
  retrying: boolean;
  deleting: boolean;
}

/**
 * One task, one line. The status word, kind, tenant and id open the row (the history and
 * the debug panel); the checkbox and the action buttons do not. A 2px left accent carries
 * the status so a wall of rows reads as a heat strip down the left edge.
 */
export const TaskListRow = (props: TaskRowProps) => {
  const { row, selected, expanded, onToggleSelect, onToggleExpand } = props;
  const actions = taskActions(row);
  const selectable = actions.canStop || actions.canDelete;

  return (
    <div
      className={cn(
        "col-span-full grid grid-cols-subgrid border-border/50 border-l-2",
        accentFor(row.queue_status)
      )}
      data-testid={`admin-internal-jobs-row-${row.task_id}`}
    >
      <div
        className={cn(
          "col-span-full grid grid-cols-subgrid items-center px-3 py-1.5 text-xs transition-colors",
          selected ? "bg-muted/40" : "hover:bg-muted/20"
        )}
      >
        <Checkbox
          checked={selected}
          onCheckedChange={onToggleSelect}
          disabled={!selectable}
          aria-label={`Select ${row.task_id}`}
          className={cn(!selectable && "invisible")}
        />
        <RowToggle row={row} expanded={expanded} onToggle={onToggleExpand} />
        <span
          className='font-mono text-muted-foreground'
          title={row.task_id}
          data-testid={`admin-internal-jobs-row-id-${row.task_id}`}
        >
          {shortId(row.task_id)}
        </span>
        <TenantCell row={row} />
        <WorkerCell workerId={row.worker_id} />
        <AttemptsCell row={row} />
        <span className='w-14 text-right text-muted-foreground tabular-nums'>
          {relativeTime(row.updated_at)}
        </span>
        <RowActions {...props} canStop={actions.canStop} dead={actions.canReenqueue} />
      </div>
      {expanded ? <TaskExpanded row={row} /> : null}
    </div>
  );
};

const RowToggle = ({
  row,
  expanded,
  onToggle
}: {
  row: TaskRow;
  expanded: boolean;
  onToggle: () => void;
}) => {
  const tone = statusTone(row.queue_status);
  const Caret = expanded ? CaretDownIcon : CaretRightIcon;
  return (
    <button
      type='button'
      onClick={onToggle}
      className='flex items-center gap-2 text-left'
      aria-expanded={expanded}
      data-testid={`admin-internal-jobs-row-toggle-${row.task_id}`}
    >
      <Caret className='size-3.5 shrink-0 text-muted-foreground' />
      <span className={cn("size-1.5 shrink-0 rounded-full", tone.accent)} aria-hidden />
      <span className={cn("font-semibold", tone.text)}>{statusLabel(row.queue_status)}</span>
      <span className='font-mono'>{taskKind(row)}</span>
    </button>
  );
};

const TenantCell = ({ row }: { row: TaskRow }) => (
  <span className='flex min-w-0 items-center gap-1.5'>
    <span className='truncate'>{tenantName(row)}</span>
    {row.org_name ? (
      <>
        <span className='shrink-0 text-subtle-foreground'>·</span>
        <span className='shrink-0 truncate text-muted-foreground'>{row.org_name}</span>
      </>
    ) : null}
  </span>
);

const WorkerCell = ({ workerId }: { workerId: string | null }) => (
  <span className='max-w-40 truncate font-mono text-muted-foreground' title={workerId ?? undefined}>
    {workerId ? shortWorker(workerId) : "—"}
  </span>
);

const AttemptsCell = ({ row }: { row: TaskRow }) => {
  const until = waitsUntil(row);
  return (
    <span className='flex items-center gap-2 whitespace-nowrap text-muted-foreground tabular-nums'>
      {attemptsLabel(row)}
      {row.paused ? (
        <span
          className={cn("inline-flex items-center gap-1", ADMIN_TONE.warn.text)}
          data-testid={`admin-internal-jobs-row-held-${row.task_id}`}
        >
          <PauseIcon className='size-3' />
          held by pause
        </span>
      ) : null}
      {until ? (
        <span data-testid={`admin-internal-jobs-row-waits-${row.task_id}`}>
          waits until {formatClock(until)}
        </span>
      ) : null}
    </span>
  );
};

const RowActions = ({
  row,
  canStop,
  dead,
  onStop,
  onRetry,
  onDelete,
  retrying,
  deleting
}: TaskRowProps & { canStop: boolean; dead: boolean }) => (
  <div className='flex w-24 shrink-0 items-center justify-end gap-0.5'>
    {canStop ? (
      <Button
        size='sm'
        variant='ghost'
        onClick={onStop}
        className='h-6 gap-1 px-1.5 text-muted-foreground hover:text-foreground'
        data-testid={`admin-internal-jobs-row-stop-${row.task_id}`}
      >
        <StopIcon className='size-3.5' />
        Stop…
      </Button>
    ) : null}
    {dead ? (
      <>
        <Button
          size='sm'
          variant='ghost'
          disabled={retrying}
          onClick={onRetry}
          className='h-6 w-6 p-0 text-muted-foreground hover:text-foreground'
          aria-label='Re-enqueue'
          title='Re-enqueue'
        >
          {retrying ? (
            <CircleNotchIcon className='size-3.5 animate-spin' />
          ) : (
            <ArrowCounterClockwiseIcon className='size-3.5' />
          )}
        </Button>
        <Button
          size='sm'
          variant='ghost'
          disabled={deleting}
          onClick={onDelete}
          className='h-6 w-6 p-0 text-muted-foreground hover:bg-destructive/10 hover:text-destructive'
          aria-label='Delete'
          title='Delete'
        >
          {deleting ? (
            <CircleNotchIcon className='size-3.5 animate-spin' />
          ) : (
            <TrashIcon className='size-3.5' />
          )}
        </Button>
      </>
    ) : null}
  </div>
);

/**
 * The debug panel, then the last retried error when there is one, then the history. One
 * full-width cell: as loose children of the row's subgrid each panel would land in a
 * column of its own and stretch the tracks every other row shares.
 */
const TaskExpanded = ({ row }: { row: TaskRow }) => (
  <div className='col-span-full min-w-0'>
    <JobDebugPanel row={row} />
    {row.last_error ? (
      <div
        className='space-y-1.5 border-border/60 border-t bg-muted/20 px-4 py-3'
        data-testid={`admin-internal-jobs-row-last-error-${row.task_id}`}
      >
        <span className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
          Last retried error
        </span>
        <p className='whitespace-pre-wrap break-words font-mono text-xs'>{row.last_error}</p>
      </div>
    ) : null}
    <TaskTimeline taskId={row.task_id} />
  </div>
);

function accentFor(status: string): string {
  switch (status) {
    case "dead":
      return "border-l-destructive";
    case "failed":
      return "border-l-warning";
    default:
      return "border-l-transparent";
  }
}
