import { ListChecksIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import {
  useBulkTaskAction,
  useCancelTask,
  useDeleteDead,
  useLatency,
  useReenqueueDead,
  useTasks
} from "@/hooks/api/internalJobs";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminLoadMore } from "@/pages/admin/components/AdminLoadMore";
import { useLive } from "../../LiveContext";
import { BulkActionBar } from "./BulkActionBar";
import { type StopTarget, StopTaskDialog } from "./StopTaskDialog";
import { TasksHeader } from "./TasksHeader";
import { TasksTable } from "./TasksTable";
import { selectedIds, taskActions, tasksCaption } from "./tasksModel";
import { useTaskFilters } from "./useTaskFilters";

const toggled = (set: ReadonlySet<string>, id: string): Set<string> => {
  const next = new Set(set);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return next;
};

/**
 * The console centerpiece: one view of the queue (live work, or finished work within a
 * time window), a page at a time, filtered on the server by status, kind and search. Each row expands into the debug panel (error,
 * decoded spec, tenant) and the task's history. Live rows can be stopped; dead ones
 * re-enqueued or deleted. Bulk paths use one summary toast and one invalidation
 * (`useBulkTaskAction`).
 */
export const JobsConsole = () => {
  const { paused } = useLive();
  const filters = useTaskFilters();
  const tasks = useTasks(filters.params, { paused });
  const latency = useLatency(24, { paused });
  const reenqueue = useReenqueueDead();
  const remove = useDeleteDead();
  const cancel = useCancelTask();
  const bulk = useBulkTaskAction();

  const [selected, setSelected] = useState<ReadonlySet<string>>(new Set());
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
  const [stopTarget, setStopTarget] = useState<StopTarget | null>(null);

  const rows = tasks.items;
  // Only rows on screen count: a bulk action never reaches a task the operator was not shown.
  const stoppable = selectedIds(rows, selected, (a) => a.canStop);
  const dead = selectedIds(rows, selected, (a) => a.canDelete);
  const selectedCount = stoppable.length + dead.length;
  const filtered = Boolean(filters.status || filters.kind || filters.query.trim());

  const toggleAll = () =>
    setSelected((prev) => {
      const pickable = rows
        .filter((r) => {
          const a = taskActions(r);
          return a.canStop || a.canDelete;
        })
        .map((r) => r.task_id);
      return pickable.every((id) => prev.has(id)) ? new Set() : new Set(pickable);
    });

  const confirmStop = (target: StopTarget) => {
    const done = () => setStopTarget(null);
    if (target.kind === "one") {
      cancel.mutate(target.row.task_id, { onSettled: done });
    } else {
      bulk.mutate(
        { kind: "stop", ids: target.ids },
        {
          onSuccess: () => setSelected(new Set()),
          onSettled: done
        }
      );
    }
  };

  const runBulk = (kind: "reenqueue" | "delete") => {
    if (kind === "delete" && !window.confirm(`Permanently delete ${dead.length} dead task(s)?`))
      return;
    bulk.mutate({ kind, ids: dead }, { onSuccess: () => setSelected(new Set()) });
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
      <TasksHeader
        caption={tasks.data ? tasksCaption(rows.length, tasks.total) : null}
        filters={filters}
        kinds={latency.data?.kinds.map((k) => k.kind) ?? []}
      />

      <AdminAsync
        query={tasks}
        noun='tasks'
        skeleton={<Skeleton className='h-48 w-full' />}
        isEmpty={() => rows.length === 0}
        empty={
          <AdminEmptyState
            icon={ListChecksIcon}
            title={filtered ? "No tasks match these filters." : "Nothing is waiting or running."}
            data-testid='admin-internal-jobs-tasks-empty'
          />
        }
      >
        {() => (
          <div className='border border-border/60 bg-card'>
            <TasksTable
              rows={rows}
              selected={selected}
              expanded={expanded}
              retryingId={reenqueue.isPending ? (reenqueue.variables ?? null) : null}
              deletingId={remove.isPending ? (remove.variables ?? null) : null}
              onToggleSelect={(id) => setSelected((prev) => toggled(prev, id))}
              onToggleAll={toggleAll}
              onToggleExpand={(id) => setExpanded((prev) => toggled(prev, id))}
              onStop={(row) => setStopTarget({ kind: "one", row })}
              onRetry={(id) => reenqueue.mutate(id)}
              onDelete={deleteOne}
            />
            <AdminLoadMore list={tasks} noun='task' />
          </div>
        )}
      </AdminAsync>

      <BulkActionBar
        selectedCount={selectedCount}
        stoppableCount={stoppable.length}
        deadCount={dead.length}
        busy={bulk.isPending ? (bulk.variables?.kind ?? null) : null}
        onClear={() => setSelected(new Set())}
        onStop={() => setStopTarget({ kind: "many", ids: stoppable })}
        onReenqueue={() => runBulk("reenqueue")}
        onDelete={() => runBulk("delete")}
      />

      <StopTaskDialog
        target={stopTarget}
        onClose={() => setStopTarget(null)}
        onConfirm={confirmStop}
        pending={cancel.isPending || bulk.isPending}
      />
    </section>
  );
};
