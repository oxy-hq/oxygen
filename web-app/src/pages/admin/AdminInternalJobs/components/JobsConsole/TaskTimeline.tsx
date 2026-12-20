import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useTaskDetail } from "@/hooks/api/internalJobs";
import { cn } from "@/libs/utils/cn";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { TaskDetail, TaskTransition } from "@/services/api/internalJobs";
import { relativeTime } from "../../../utils";
import { TaskTree } from "./TaskTree";
import { elapsedLabel, eventLabel, eventTone, shortWorker } from "./tasksModel";

/**
 * A task's history, fetched only while its row is expanded: what happened to it, oldest
 * first, and the tree of tasks it belongs to when it has one.
 */
export const TaskTimeline = ({ taskId }: { taskId: string }) => {
  const detail = useTaskDetail(taskId, true);
  return (
    <div
      className='space-y-3 border-border/60 border-t bg-muted/20 px-4 py-4'
      data-testid={`admin-internal-jobs-timeline-${taskId}`}
    >
      <span className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
        History
      </span>
      <AdminAsync
        query={detail}
        noun='the task history'
        skeleton={<Skeleton className='h-16 w-full' />}
      >
        {(data) => <TimelineBody detail={data} />}
      </AdminAsync>
    </div>
  );
};

const TimelineBody = ({ detail }: { detail: TaskDetail }) => (
  <>
    {detail.transitions.length === 0 ? (
      <p className='text-muted-foreground text-xs' data-testid='admin-internal-jobs-timeline-empty'>
        No history recorded for this task.
      </p>
    ) : (
      <ol className='space-y-2' data-testid='admin-internal-jobs-timeline-list'>
        {detail.transitions.map((t) => (
          <TransitionItem key={t.id} transition={t} />
        ))}
      </ol>
    )}
    {detail.tree.length > 1 ? (
      <TaskTree tree={detail.tree} currentId={detail.task.task_id} />
    ) : null}
  </>
);

const TransitionItem = ({ transition: t }: { transition: TaskTransition }) => {
  const tone = ADMIN_TONE[eventTone(t.event)];
  const elapsed = elapsedLabel(t);
  return (
    <li className='flex gap-2 text-xs' data-testid={`admin-internal-jobs-timeline-event-${t.id}`}>
      <span className={cn("mt-1.5 size-1.5 shrink-0 rounded-full", tone.dot)} aria-hidden />
      <div className='min-w-0 flex-1 space-y-0.5'>
        <div className='flex flex-wrap items-baseline gap-x-3 gap-y-0.5'>
          <span className={cn("font-medium", tone.text)}>{eventLabel(t.event)}</span>
          <span className='text-muted-foreground tabular-nums' title={t.at}>
            {new Date(t.at).toLocaleString()} · {relativeTime(t.at)}
          </span>
          {t.worker_id ? (
            <span className='truncate font-mono text-muted-foreground' title={t.worker_id}>
              {shortWorker(t.worker_id)}
            </span>
          ) : null}
          {elapsed ? <span className='text-muted-foreground tabular-nums'>{elapsed}</span> : null}
        </div>
        {t.detail ? (
          <p className='whitespace-pre-wrap break-words font-mono text-muted-foreground'>
            {t.detail}
          </p>
        ) : null}
      </div>
    </li>
  );
};
