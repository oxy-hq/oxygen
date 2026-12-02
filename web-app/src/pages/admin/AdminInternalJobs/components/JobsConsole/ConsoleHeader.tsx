import { MagnifyingGlassIcon } from "@phosphor-icons/react";
import { segmentOff, segmentOn, segmentRow } from "@/components/ui/reference/tokens";
import { Checkbox } from "@/components/ui/shadcn/checkbox";
import { cn } from "@/libs/utils/cn";
import type { Filter } from "./consoleView";

const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "failed", label: "Failed" },
  { id: "dead", label: "Dead" }
];

/**
 * The console's title row: what the list is of (`caption`, from `listCaption`), the status
 * tabs with their counts among the rows the search matches, the search, and "Select all
 * dead".
 */
export const ConsoleHeader = ({
  caption,
  filter,
  onFilter,
  counts,
  query,
  onQuery,
  hasDead,
  allDeadSelected,
  onToggleAllDead
}: {
  caption: string | null;
  filter: Filter;
  onFilter: (f: Filter) => void;
  counts: Record<Filter, number>;
  query: string;
  onQuery: (q: string) => void;
  hasDead: boolean;
  allDeadSelected: boolean;
  onToggleAllDead: () => void;
}) => (
  <header className='flex flex-wrap items-center justify-between gap-3'>
    <div className='flex items-center gap-3'>
      <h3 className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
        Failures
      </h3>
      {caption ? (
        <span
          className='text-muted-foreground text-xs tabular-nums'
          data-testid='admin-internal-jobs-console-caption'
        >
          {caption}
        </span>
      ) : null}
      <div className={segmentRow}>
        {FILTERS.map((f) => (
          <button
            key={f.id}
            type='button'
            onClick={() => onFilter(f.id)}
            className={cn(
              " px-2 py-1 font-semibold text-xs uppercase tracking-eyebrow transition-colors",
              filter === f.id ? segmentOn : segmentOff
            )}
            aria-pressed={filter === f.id}
            data-testid={`admin-internal-jobs-console-filter-${f.id}`}
          >
            {f.label}
            <span className='ml-1.5 tabular-nums opacity-60'>{counts[f.id]}</span>
          </button>
        ))}
      </div>
    </div>
    <div className='flex items-center gap-3'>
      <div className='relative'>
        <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground' />
        <input
          value={query}
          onChange={(e) => onQuery(e.target.value)}
          placeholder='Filter by task, workspace, org, worker, error…'
          className='h-7 w-64 border border-border/60 bg-card pr-2 pl-7 font-mono text-2xs outline-none placeholder:text-muted-foreground/60 focus:border-border focus:ring-1 focus:ring-ring'
          aria-label='Filter jobs'
        />
      </div>
      {hasDead ? (
        <button
          type='button'
          onClick={onToggleAllDead}
          className='flex shrink-0 items-center gap-2 text-2xs text-muted-foreground hover:text-foreground'
        >
          <Checkbox checked={allDeadSelected} aria-label='Select all dead' />
          Select all dead
        </button>
      ) : null}
    </div>
  </header>
);

/** The footer that draws the next page of rows; absent once every row is drawn. */
export const ShowMore = ({
  shown,
  total,
  page,
  onMore
}: {
  shown: number;
  total: number;
  page: number;
  onMore: () => void;
}) =>
  total > shown ? (
    <button
      type='button'
      onClick={onMore}
      className='w-full border-border/60 border-t px-3 py-2 text-left text-muted-foreground text-xs hover:bg-muted/20 hover:text-foreground'
      data-testid='admin-internal-jobs-console-more'
    >
      Showing {shown} of {total} · show {Math.min(page, total - shown)} more
    </button>
  ) : null;
