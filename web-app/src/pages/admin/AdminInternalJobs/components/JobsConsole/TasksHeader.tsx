import { MagnifyingGlassIcon, XIcon } from "@phosphor-icons/react";
import { segmentOff, segmentOn, segmentRow } from "@/components/ui/reference/tokens";
import { Input } from "@/components/ui/shadcn/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue
} from "@/components/ui/shadcn/select";
import { cn } from "@/libs/utils/cn";
import { AdminInfo } from "@/pages/admin/components/AdminInfo";
import { customStatuses, SINCE_OPTIONS, type SinceId, TASK_TABS } from "./tasksModel";
import type { TaskFilters } from "./useTaskFilters";

/**
 * The console's title row: the status tabs, the kind filter and the search. All three
 * live in the URL (`useTaskFilters`) and the server applies them, so the tabs carry no
 * counts of their own: the caption says how many tasks the view holds.
 */
export const TasksHeader = ({
  caption,
  filters,
  kinds
}: {
  /** "N of M tasks", once the list has answered. */
  caption: string | null;
  filters: TaskFilters;
  /** The kinds the work-by-kind reading knows; the filter's options. */
  kinds: string[];
}) => {
  // The kind a link names stays selectable even when no recent claim has it.
  const options = filters.kind && !kinds.includes(filters.kind) ? [filters.kind, ...kinds] : kinds;
  return (
    <header className='flex flex-wrap items-center justify-between gap-3'>
      <div className='flex flex-wrap items-center gap-3'>
        <h3 className='flex items-center gap-1.5 font-semibold text-md'>
          Tasks
          <AdminInfo>
            Live tasks, newest first; finished ones, latest finished first. Waiting tasks are
            claimable now or at the time shown; running tasks are held by a worker. Stop asks the
            task&rsquo;s run to end.
          </AdminInfo>
        </h3>
        {caption ? (
          <span
            className='text-muted-foreground text-xs tabular-nums'
            data-testid='admin-internal-jobs-console-caption'
          >
            {caption}
          </span>
        ) : null}
        <div className={segmentRow} data-testid='admin-internal-jobs-console-tabs'>
          {TASK_TABS.map((t) => (
            <button
              key={t.id}
              type='button'
              onClick={() => filters.setTab(t.id)}
              className={cn(
                "px-2 py-1 font-semibold text-xs uppercase tracking-eyebrow transition-colors",
                filters.tab === t.id ? segmentOn : segmentOff
              )}
              aria-pressed={filters.tab === t.id}
              data-testid={`admin-internal-jobs-console-filter-${t.id}`}
            >
              {t.label}
            </button>
          ))}
        </div>
        {filters.tab === null && filters.status ? (
          <button
            type='button'
            onClick={filters.clearStatus}
            className='inline-flex items-center gap-1 border border-border-subtle px-2 py-1 text-xs hover:bg-muted/40'
            data-testid='admin-internal-jobs-console-status-chip'
          >
            {customStatuses(filters.status).join(" + ")}
            <XIcon className='size-3' />
            <span className='sr-only'>Clear the status filter</span>
          </button>
        ) : null}
      </div>
      <div className='flex items-center gap-2'>
        {filters.showSince ? (
          <Select value={filters.since} onValueChange={(v) => filters.setSince(v as SinceId)}>
            <SelectTrigger
              className='h-8 w-40'
              aria-label='Time window'
              data-testid='admin-internal-jobs-console-filter-since'
            >
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {SINCE_OPTIONS.map((o) => (
                <SelectItem key={o.id} value={o.id}>
                  {o.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        ) : null}
        <Select
          value={filters.kind ?? "all"}
          onValueChange={(v) => filters.setKind(v === "all" ? null : v)}
        >
          <SelectTrigger className='h-8 w-40' data-testid='admin-internal-jobs-console-filter-kind'>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value='all'>All kinds</SelectItem>
            {options.map((k) => (
              <SelectItem key={k} value={k}>
                {k}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className='relative'>
          <MagnifyingGlassIcon className='absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground' />
          <Input
            value={filters.queryInput}
            onChange={(e) => filters.setQueryInput(e.target.value)}
            placeholder='Task, run, workspace, org, user, error…'
            className='h-8 w-64 pl-7 font-mono text-xs md:text-xs'
            aria-label='Search tasks'
            data-testid='admin-internal-jobs-console-search'
          />
        </div>
      </div>
    </header>
  );
};
