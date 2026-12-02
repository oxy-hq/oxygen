import { CheckCircleIcon } from "@phosphor-icons/react";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { toast } from "sonner";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import {
  useDeleteDead,
  useQueueStats,
  useRecentFailures,
  useReenqueueDead
} from "@/hooks/api/internalJobs";
import queryKeys from "@/hooks/api/queryKey";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { InternalJobsService } from "@/services/api/internalJobs";
import { useLive } from "../../LiveContext";
import { BulkActionBar } from "./BulkActionBar";
import { ConsoleHeader, ShowMore } from "./ConsoleHeader";
import {
  drawnDeadIds,
  emptyTitle,
  type Filter,
  listCaption,
  viewCounts,
  visibleRows
} from "./consoleView";
import { JobRow } from "./JobRow";

const LIMIT = 200;
/**
 * Rows drawn at once. Each row is three focusable controls, so 200 was ~600 tab stops
 * before the browser below; the rest are one click away.
 */
const PAGE = 50;

/**
 * The console centerpiece: a dense, expandable table of failed + dead jobs,
 * each row drillable into a full debug panel (error, decoded spec, the
 * workspace / org / user it belongs to). This is the primary surface — the
 * charts above it are at-a-glance context, this is where the operator works.
 *
 * Selection + bulk retry/delete apply to `dead` rows only. Bulk paths call
 * the service directly so the per-mutation toast/invalidate from the single
 * hooks don't fire N times — one summary toast, one invalidation.
 */
export const JobsConsole = () => {
  const { paused } = useLive();
  const qc = useQueryClient();
  const failures = useRecentFailures(LIMIT, { paused });
  const data = failures.data;
  const stats = useQueueStats({ paused });
  const retained = stats.data ? stats.data.total.failed + stats.data.total.dead : null;
  const reenqueue = useReenqueueDead();
  const remove = useDeleteDead();

  const [filter, setFilter] = useState<Filter>("all");
  // The search lives in the URL (`?q=`), so the "Failing now" groups above can narrow
  // this list to one cause's jobs, and a pasted link shows the same rows.
  const [params, setParams] = useSearchParams();
  const query = params.get("q") ?? "";
  const setQuery = (next: string) => {
    const update = new URLSearchParams(params);
    if (next) update.set("q", next);
    else update.delete("q");
    setParams(update, { replace: true });
  };
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [isBulking, setIsBulking] = useState<"reenqueue" | "delete" | null>(null);

  const rows = useMemo(() => visibleRows(data ?? [], filter, query), [data, filter, query]);
  // How far down the list is drawn, for one view: a new filter or search starts at the
  // first page again without an effect to reset it.
  const view = `${filter}\u0000${query}`;
  const [page, setPage] = useState({ view, shown: PAGE });
  const shown = page.view === view ? page.shown : PAGE;

  const drawn = useMemo(() => rows.slice(0, shown), [rows, shown]);
  // Selection, "Select all dead" and the bulk actions reach only rows on screen: a bulk
  // delete must never take a dead job the operator was not shown (F1 on #4887).
  const deadIds = useMemo(() => drawnDeadIds(rows, shown), [rows, shown]);

  // Drop selections that have left the visible/filtered set so the bulk bar
  // count stays honest.
  useEffect(() => {
    const live = new Set(deadIds);
    setSelected((prev) => {
      const next = new Set<string>();
      prev.forEach((id) => {
        if (live.has(id)) next.add(id);
      });
      return next.size === prev.size ? prev : next;
    });
  }, [deadIds]);

  const counts = useMemo(() => viewCounts(data ?? [], query), [data, query]);

  const toggleSelect = (taskId: string) =>
    setSelected((prev) => {
      const next = new Set(prev);
      if (next.has(taskId)) next.delete(taskId);
      else next.add(taskId);
      return next;
    });

  const toggleExpand = (taskId: string) =>
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(taskId)) next.delete(taskId);
      else next.add(taskId);
      return next;
    });

  const allDeadSelected = deadIds.length > 0 && deadIds.every((id) => selected.has(id));
  const toggleAllDead = () =>
    setSelected((prev) => {
      if (allDeadSelected) return new Set([...prev].filter((id) => !deadIds.includes(id)));
      const next = new Set(prev);
      for (const id of deadIds) next.add(id);
      return next;
    });

  const runBulk = async (kind: "reenqueue" | "delete") => {
    const ids = [...selected];
    if (ids.length === 0) return;
    if (kind === "delete" && !window.confirm(`Permanently delete ${ids.length} dead task(s)?`))
      return;
    setIsBulking(kind);
    try {
      const op =
        kind === "reenqueue" ? InternalJobsService.reenqueueDead : InternalJobsService.deleteDead;
      const results = await Promise.allSettled(ids.map((id) => op(id)));
      const ok = results.filter((r) => r.status === "fulfilled").length;
      const failed = results.length - ok;
      const verb = kind === "reenqueue" ? "Re-enqueued" : "Deleted";
      if (ok > 0 && failed === 0) toast.success(`${verb} ${ok} task${ok === 1 ? "" : "s"}`);
      else if (ok > 0) toast.success(`${verb} ${ok} / ${results.length} (${failed} failed)`);
      else toast.error(`Failed to ${kind === "reenqueue" ? "re-enqueue" : "delete"} ${failed}`);
      qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
      setSelected(new Set());
    } finally {
      setIsBulking(null);
    }
  };

  const deleteOne = (taskId: string) => {
    if (window.confirm(`Permanently delete dead task ${taskId}?`)) remove.mutate(taskId);
  };

  return (
    <section
      className='space-y-3'
      id='admin-internal-jobs-console'
      data-testid='admin-internal-jobs-console'
    >
      <ConsoleHeader
        caption={data ? listCaption(data.length, LIMIT, retained) : null}
        filter={filter}
        onFilter={setFilter}
        counts={counts}
        query={query}
        onQuery={setQuery}
        hasDead={deadIds.length > 0}
        allDeadSelected={allDeadSelected}
        onToggleAllDead={toggleAllDead}
      />

      {/* `isEmpty` reads `rows`, not the fetched array: the filter and the search
          box narrow client-side, so "nothing to show" is a property of the view,
          not of the response. */}
      <AdminAsync
        query={failures}
        noun='jobs'
        skeleton={<Skeleton className='h-48 w-full' />}
        isEmpty={() => rows.length === 0}
        empty={
          <AdminEmptyState
            icon={CheckCircleIcon}
            title={emptyTitle(filter, query)}
            description={query.trim() ? "Try a broader filter." : "The worker fleet is healthy."}
          />
        }
      >
        {() => (
          <div className='overflow-hidden border border-border/60 bg-card'>
            <div className='grid grid-cols-[auto_auto_minmax(0,1fr)_auto_auto_auto_auto] gap-3 border-border/60 border-b bg-muted/30 px-3 py-2 font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
              <span className='w-4' aria-hidden />
              <span>Type · Status</span>
              <span>Workspace · Org</span>
              <span className='max-w-40'>Worker</span>
              <span>Claims</span>
              <span className='w-14 text-right'>Age</span>
              <span className='w-12' aria-hidden />
            </div>
            <div className='divide-y divide-border/50'>
              {drawn.map((row) => (
                <JobRow
                  key={row.task_id}
                  row={row}
                  selected={selected.has(row.task_id)}
                  onToggleSelect={() => toggleSelect(row.task_id)}
                  expanded={expanded.has(row.task_id)}
                  onToggleExpand={() => toggleExpand(row.task_id)}
                  onRetry={() => reenqueue.mutate(row.task_id)}
                  onDelete={() => deleteOne(row.task_id)}
                  retrying={reenqueue.isPending && reenqueue.variables === row.task_id}
                  deleting={remove.isPending && remove.variables === row.task_id}
                />
              ))}
            </div>
            <ShowMore
              shown={shown}
              total={rows.length}
              page={PAGE}
              onMore={() => setPage({ view, shown: shown + PAGE })}
            />
          </div>
        )}
      </AdminAsync>

      <BulkActionBar
        selectedCount={selected.size}
        onClear={() => setSelected(new Set())}
        onReenqueue={() => runBulk("reenqueue")}
        onDelete={() => runBulk("delete")}
        isReenqueueing={isBulking === "reenqueue"}
        isDeleting={isBulking === "delete"}
      />
    </section>
  );
};
