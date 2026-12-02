import { cn } from "@/libs/shadcn/utils";
import type { DecisionRunStatus } from "@/types/decision";
import { STATUS_LABELS } from "../format";

/** Tinted surfaces with foreground text, so the colour never carries the contrast. */
const SURFACE: Record<DecisionRunStatus, string> = {
  queued: "border-border bg-muted/50",
  running: "border-info/50 bg-info/10",
  done: "border-success/40 bg-success/10",
  partial: "border-warning/50 bg-warning/10",
  failed: "border-destructive/40 bg-destructive/10",
  cancelled: "border-border bg-transparent text-muted-foreground"
};

/** A run's status as a pill. An unknown status (version skew) reads as itself, neutral. */
export default function RunStatusBadge({ status }: { status: string }) {
  const known = status in SURFACE ? (status as DecisionRunStatus) : null;
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 font-medium text-xs",
        known ? SURFACE[known] : "border-border"
      )}
      data-testid='decision-run-status'
      data-status={status}
    >
      {status === "running" && (
        <span aria-hidden className='size-1.5 animate-pulse rounded-full bg-info' />
      )}
      {known ? STATUS_LABELS[known] : status}
    </span>
  );
}
