import { CircleNotchIcon } from "@phosphor-icons/react";
import { type ReactNode, useEffect, useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";

/** How long a read is out before the page says Airhouse is slow. */
export const SLOW_AFTER_MS = 5000;

/** One line that says a read is still out, and of what. */
export const ReadingNote = ({
  id,
  children
}: {
  /** Keys the test id. */
  id: string;
  children: ReactNode;
}) => (
  <p
    role='status'
    data-testid={`admin-airhouse-monitor-${id}-reading`}
    className='flex items-start gap-2 text-muted-foreground text-xs'
  >
    <CircleNotchIcon
      aria-hidden
      className='mt-0.5 size-3 shrink-0 animate-spin motion-reduce:animate-none'
    />
    <span>{children}</span>
  </p>
);

/** True once `ms` have passed since the component mounted. */
function useElapsed(ms: number): boolean {
  const [elapsed, setElapsed] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setElapsed(true), ms);
    return () => clearTimeout(timer);
  }, [ms]);
  return elapsed;
}

/**
 * What a page shows while its read is out: a line naming what is being read, over grey
 * bars where the content will be. Bars alone look like an empty page for the seconds
 * Airhouse can take; the line says the page is waiting, and after a few seconds that
 * Airhouse is the one being slow.
 */
export const MonitorLoading = ({
  id,
  what,
  rows = 6
}: {
  /** Keys the test id. */
  id: string;
  /** What is being read, as it reads after "Reading": "the tenants", "activity". */
  what: string;
  rows?: number;
}) => {
  const slow = useElapsed(SLOW_AFTER_MS);
  return (
    <div className='space-y-3'>
      <ReadingNote id={id}>
        Reading {what} from Airhouse.
        {slow ? " Airhouse is taking longer than usual to answer. Still waiting." : null}
      </ReadingNote>
      <div className='space-y-2'>
        {Array.from({ length: rows }, (_, i) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: static skeleton placeholders
          <Skeleton key={i} className='h-10 w-full' />
        ))}
      </div>
    </div>
  );
};
