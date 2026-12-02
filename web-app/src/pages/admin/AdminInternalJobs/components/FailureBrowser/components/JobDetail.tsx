import { ArrowCounterClockwiseIcon, CircleNotchIcon, TrashIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { useDeleteDead, useReenqueueDead } from "@/hooks/api/internalJobs";
import { CopyableId } from "@/pages/admin/components/CopyableId";
import type { QueueRow } from "@/services/api/internalJobs";
import { JobDebugPanel } from "../../JobsConsole/JobDebugPanel";

/**
 * One job, in the pane: the console's debug panel (error, tenant, claims, decoded spec),
 * plus the two actions a dead job takes. A failed job still has retries left, so it has
 * nothing to act on here.
 */
export const JobDetail = ({ job }: { job: QueueRow }) => (
  <div className='flex min-w-0 flex-col gap-3' data-testid='admin-internal-jobs-job-detail'>
    <header className='flex items-center justify-between gap-3'>
      <div className='flex min-w-0 items-center gap-2 text-xs'>
        <span className='font-medium'>{job.queue_status}</span>
        <CopyableId value={job.task_id} head={24} />
      </div>
      {job.queue_status === "dead" ? <DeadActions taskId={job.task_id} /> : null}
    </header>
    <JobDebugPanel row={job} />
  </div>
);

const DeadActions = ({ taskId }: { taskId: string }) => {
  const reenqueue = useReenqueueDead();
  const remove = useDeleteDead();
  const onDelete = () => {
    if (window.confirm(`Permanently delete dead task ${taskId}?`)) remove.mutate(taskId);
  };
  return (
    <div className='flex shrink-0 gap-2'>
      <Button
        size='sm'
        variant='outline'
        className='h-7 gap-1.5 text-xs'
        disabled={reenqueue.isPending}
        onClick={() => reenqueue.mutate(taskId)}
        data-testid='admin-internal-jobs-job-reenqueue'
      >
        {reenqueue.isPending ? (
          <CircleNotchIcon className='size-3 animate-spin' />
        ) : (
          <ArrowCounterClockwiseIcon className='size-3' />
        )}
        Re-enqueue
      </Button>
      <Button
        size='sm'
        variant='outline'
        className='h-7 gap-1.5 text-xs hover:text-destructive'
        disabled={remove.isPending}
        onClick={onDelete}
        data-testid='admin-internal-jobs-job-delete'
      >
        <TrashIcon className='size-3' />
        Delete
      </Button>
    </div>
  );
};
