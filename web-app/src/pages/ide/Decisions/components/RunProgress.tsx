import { cn } from "@/libs/shadcn/utils";
import type { DecisionProgress } from "@/types/decision";
import { progressLabel, progressPercent } from "../format";

/** A bar of batches done against those planned, and the words for it. */
export default function RunProgress({
  status,
  progress
}: {
  status: string;
  progress: DecisionProgress;
}) {
  const pct = status === "done" ? 100 : progressPercent(progress);
  return (
    <div className='min-w-32'>
      <div
        className='h-1.5 overflow-hidden rounded-full bg-muted'
        role='progressbar'
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={pct ?? undefined}
        aria-label='Run progress'
      >
        <div
          className={cn(
            "h-full rounded-full transition-[width]",
            status === "failed"
              ? "bg-destructive"
              : status === "partial"
                ? "bg-warning"
                : "bg-primary"
          )}
          style={{ width: `${pct ?? 0}%` }}
        />
      </div>
      <div className='mt-1 text-muted-foreground text-xs'>{progressLabel(status, progress)}</div>
    </div>
  );
}
