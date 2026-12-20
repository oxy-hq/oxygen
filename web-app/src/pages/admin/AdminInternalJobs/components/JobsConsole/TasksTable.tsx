import { Checkbox } from "@/components/ui/shadcn/checkbox";
import type { TaskRow } from "@/services/api/internalJobs";
import { TASK_GRID, TaskListRow } from "./TaskListRow";
import { taskActions } from "./tasksModel";

const HEADER = "font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow";

/** What the table needs to draw rows and report what the operator did to them. */
export interface TasksTableProps {
  rows: readonly TaskRow[];
  selected: ReadonlySet<string>;
  expanded: ReadonlySet<string>;
  retryingId: string | null;
  deletingId: string | null;
  onToggleSelect: (taskId: string) => void;
  onToggleAll: () => void;
  onToggleExpand: (taskId: string) => void;
  onStop: (row: TaskRow) => void;
  onRetry: (taskId: string) => void;
  onDelete: (taskId: string) => void;
}

/**
 * One grid container: the header and every row are `grid-cols-subgrid` children of it, so
 * the columns are real columns. The header's two wrappers mirror a row's (accent edge,
 * padding), which keeps its tracks the width the rows' are.
 */
export const TasksTable = (props: TasksTableProps) => {
  const { rows, selected } = props;
  const selectable = rows.filter((r) => {
    const a = taskActions(r);
    return a.canStop || a.canDelete;
  });
  const allSelected = selectable.length > 0 && selectable.every((r) => selected.has(r.task_id));
  return (
    <div
      className={`${TASK_GRID} overflow-hidden border border-border/60 bg-card`}
      data-testid='admin-internal-jobs-tasks-table'
    >
      <div className='col-span-full grid grid-cols-subgrid border-transparent border-l-2 bg-muted/30'>
        <div className='col-span-full grid grid-cols-subgrid items-center px-3 py-2'>
          {selectable.length > 0 ? (
            <Checkbox
              checked={allSelected}
              onCheckedChange={props.onToggleAll}
              aria-label='Select all tasks that can be stopped or deleted'
              data-testid='admin-internal-jobs-tasks-select-all'
            />
          ) : (
            <span className='w-4' aria-hidden />
          )}
          <span className={HEADER}>Status · Kind</span>
          <span className={HEADER}>Task</span>
          <span className={HEADER}>Workspace · Org</span>
          <span className={HEADER}>Worker</span>
          <span className={HEADER}>Attempts</span>
          <span className={`w-14 text-right ${HEADER}`}>Updated</span>
          <span className='w-24' aria-hidden />
        </div>
      </div>
      <div className='col-span-full grid grid-cols-subgrid divide-y divide-border/50'>
        {rows.map((row) => (
          <TaskListRow
            key={row.task_id}
            row={row}
            selected={selected.has(row.task_id)}
            expanded={props.expanded.has(row.task_id)}
            onToggleSelect={() => props.onToggleSelect(row.task_id)}
            onToggleExpand={() => props.onToggleExpand(row.task_id)}
            onStop={() => props.onStop(row)}
            onRetry={() => props.onRetry(row.task_id)}
            onDelete={() => props.onDelete(row.task_id)}
            retrying={props.retryingId === row.task_id}
            deleting={props.deletingId === row.task_id}
          />
        ))}
      </div>
    </div>
  );
};
