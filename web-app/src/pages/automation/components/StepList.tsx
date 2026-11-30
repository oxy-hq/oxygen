/**
 * Step list for a automation run — vertical layout with status indicators
 * and a small grey dot on cache-hit rows.
 *
 * Intentionally minimal: this is the v1 of the new agentic-automations page
 * and replaces the React-Flow diagram for now. The diagram can come back
 * later, but most users only care about per-step status + the live log.
 */

import {
  CheckCircleIcon,
  CircleDashedIcon,
  CircleNotchIcon,
  XCircleIcon
} from "@phosphor-icons/react";

import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger
} from "@/components/ui/shadcn/tooltip";
import type { RunStepState } from "@/hooks/api/agentic-automations/useAgenticAutomations";
import { cn } from "@/libs/shadcn/utils";

type Props = {
  steps: RunStepState[];
};

export const StepList = ({ steps }: Props) => {
  if (steps.length === 0) {
    return (
      <div className='flex h-full items-center justify-center text-muted-foreground'>
        Waiting for the run to start…
      </div>
    );
  }
  return (
    <TooltipProvider delayDuration={200}>
      <ol className='flex flex-col gap-2 p-4'>
        {steps.map((step, idx) => (
          <StepRow key={step.name} step={step} index={idx} />
        ))}
      </ol>
    </TooltipProvider>
  );
};

const StepRow = ({ step, index }: { step: RunStepState; index: number }) => {
  return (
    <li
      className={cn(
        "flex items-center gap-3 rounded-md border bg-card px-3 py-2",
        step.status === "running" && "border-status-info-line",
        step.status === "failed" && "border-status-error-line",
        step.status === "cached" && "border-muted-foreground/30 bg-muted/30",
        // Skipped rows fade out: the step never ran, so the row should
        // recede visually compared to active/completed steps.
        step.status === "skipped" && "opacity-50"
      )}
    >
      <span className='font-mono text-muted-foreground text-xs tabular-nums'>
        {String(index + 1).padStart(2, "0")}
      </span>
      <StatusIcon status={step.status} />
      <span className='flex-1 truncate font-medium text-md'>{step.name}</span>
      <span className='text-muted-foreground text-xs'>{step.taskType}</span>
      {step.status === "cached" && (
        <Tooltip>
          <TooltipTrigger asChild>
            {/* The grey "reused" dot — single visual cue for cache hits.
                Tooltip provides the accessible label; the dot itself is decorative. */}
            <span
              role='img'
              aria-label='Reused from a prior run'
              className='inline-block size-2 rounded-full bg-muted-foreground/60'
            />
          </TooltipTrigger>
          <TooltipContent side='left'>
            Reused from run{step.priorRunId ? ` ${shortenId(step.priorRunId)}` : ""}
          </TooltipContent>
        </Tooltip>
      )}
      {step.status === "failed" && step.errorMessage && (
        <Tooltip>
          <TooltipTrigger asChild>
            <span className='text-destructive text-xs'>error</span>
          </TooltipTrigger>
          <TooltipContent side='left'>{step.errorMessage}</TooltipContent>
        </Tooltip>
      )}
    </li>
  );
};

const StatusIcon = ({ status }: { status: RunStepState["status"] }) => {
  switch (status) {
    case "pending":
    case "skipped":
      // Same dashed-circle glyph for both — distinguished by row-level
      // opacity (skipped fades out) and the heading label.
      return <CircleDashedIcon className='size-4 text-muted-foreground' />;
    case "running":
      return <CircleNotchIcon className='size-4 animate-spin text-status-info' />;
    case "success":
    case "cached":
      return <CheckCircleIcon className='size-4 text-status-success' />;
    case "failed":
      return <XCircleIcon className='size-4 text-status-error' />;
  }
};

function shortenId(id: string): string {
  return id.length <= 8 ? id : `${id.slice(0, 8)}…`;
}
