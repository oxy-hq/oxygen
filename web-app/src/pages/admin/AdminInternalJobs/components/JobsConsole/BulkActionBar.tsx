import {
  ArrowCounterClockwiseIcon,
  CircleNotchIcon,
  StopIcon,
  TrashIcon,
  XIcon
} from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import type { BulkTaskKind } from "@/hooks/api/internalJobs";

/**
 * Sticky bottom action bar shown when rows are selected. A selection can hold live rows
 * (Stop) and dead ones (Re-enqueue, Delete), and each action offers only the rows it
 * applies to, with their count. The caller runs the batch and says which kind is running
 * (`busy`) so the bar shows one "working" state for the whole batch.
 */
export const BulkActionBar = ({
  selectedCount,
  stoppableCount,
  deadCount,
  busy,
  onClear,
  onStop,
  onReenqueue,
  onDelete
}: {
  selectedCount: number;
  stoppableCount: number;
  deadCount: number;
  busy: BulkTaskKind | null;
  onClear: () => void;
  onStop: () => void;
  onReenqueue: () => void;
  onDelete: () => void;
}) => {
  if (selectedCount === 0) return null;
  return (
    <div
      className='fixed bottom-6 left-1/2 z-30 flex -translate-x-1/2 items-center gap-2 rounded-full border border-border bg-popover px-3 py-2 text-popover-foreground shadow-lg'
      data-testid='admin-internal-jobs-bulk-bar'
    >
      <span className='font-medium text-xs tabular-nums'>{selectedCount} selected</span>
      <Button
        variant='ghost'
        size='sm'
        onClick={onClear}
        className='h-7 gap-1 px-2 text-muted-foreground'
      >
        <XIcon className='size-3.5' />
        Clear
      </Button>
      {stoppableCount > 0 ? (
        <BulkButton
          label={`Stop… ${stoppableCount}`}
          busy={busy === "stop"}
          disabled={busy !== null}
          onClick={onStop}
          testId='admin-internal-jobs-bulk-stop'
          icon={<StopIcon className='size-3.5' />}
        />
      ) : null}
      {deadCount > 0 ? (
        <>
          <BulkButton
            label={`Re-enqueue ${deadCount}`}
            busy={busy === "reenqueue"}
            disabled={busy !== null}
            onClick={onReenqueue}
            testId='admin-internal-jobs-bulk-reenqueue'
            icon={<ArrowCounterClockwiseIcon className='size-3.5' />}
          />
          <BulkButton
            label={`Delete ${deadCount}`}
            busy={busy === "delete"}
            disabled={busy !== null}
            onClick={onDelete}
            testId='admin-internal-jobs-bulk-delete'
            icon={<TrashIcon className='size-3.5' />}
            destructive
          />
        </>
      ) : null}
    </div>
  );
};

const BulkButton = ({
  label,
  busy,
  disabled,
  onClick,
  testId,
  icon,
  destructive
}: {
  label: string;
  busy: boolean;
  disabled: boolean;
  onClick: () => void;
  testId: string;
  icon: React.ReactNode;
  destructive?: boolean;
}) => (
  <Button
    variant='outline'
    size='sm'
    onClick={onClick}
    disabled={disabled}
    className={
      destructive
        ? "h-7 gap-1.5 text-destructive hover:bg-destructive/10 hover:text-destructive"
        : "h-7 gap-1.5"
    }
    data-testid={testId}
  >
    {busy ? <CircleNotchIcon className='size-3.5 animate-spin' /> : icon}
    {label}
  </Button>
);
