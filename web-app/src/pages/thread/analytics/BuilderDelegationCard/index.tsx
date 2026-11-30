import {
  CaretRightIcon,
  CheckCircleIcon,
  CircleNotchIcon,
  HammerIcon,
  XCircleIcon
} from "@phosphor-icons/react";

import type { BuilderDelegationItem, SelectableItem } from "@/hooks/analyticsSteps";
import { cn } from "@/libs/shadcn/utils";

interface BuilderDelegationCardProps {
  item: BuilderDelegationItem;
  onSelect: (item: SelectableItem) => void;
  /** Whether the delegation's panel is open; undefined when the host tracks no selection. */
  pressed?: boolean;
}

export default function BuilderDelegationCard({
  item,
  onSelect,
  pressed
}: BuilderDelegationCardProps) {
  const isRunning = item.status === "running";
  const isDone = item.status === "done";

  return (
    <div
      data-testid='builder-delegation-card'
      className={cn(
        "space-y-2 rounded-lg border p-3 text-md",
        isRunning ? "border-status-info-line bg-status-info-bg" : "border-border bg-muted/30"
      )}
    >
      {/* Header */}
      <div className='flex items-center justify-between'>
        <div className='flex items-center gap-2'>
          {isRunning ? (
            <CircleNotchIcon className='h-4 w-4 animate-spin text-status-info' />
          ) : isDone ? (
            <CheckCircleIcon className='h-4 w-4 text-status-success' />
          ) : (
            <XCircleIcon className='h-4 w-4 text-status-error' />
          )}
          <HammerIcon className='h-4 w-4 text-muted-foreground' />
          <span className='font-medium'>Builder Agent</span>
        </div>
        <span className='text-muted-foreground text-xs capitalize'>{item.status}</span>
      </div>

      {/* Request description */}
      <p className='line-clamp-2 text-muted-foreground text-xs'>{item.request}</p>

      {/* Error message */}
      {item.error && <p className='text-destructive text-xs'>{item.error}</p>}

      {/* View details button */}
      <button
        type='button'
        aria-pressed={pressed}
        onClick={() => onSelect(item)}
        className='flex items-center gap-1 text-link text-xs hover:underline'
        data-testid='view-details-button'
      >
        View details
        <CaretRightIcon className='h-3 w-3' />
      </button>
    </div>
  );
}
