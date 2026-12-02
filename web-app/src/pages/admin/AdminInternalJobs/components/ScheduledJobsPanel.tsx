import { CircleNotchIcon, ClockIcon, PlayIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useRunScheduledJob, useScheduledJobs } from "@/hooks/api/internalJobs";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { ScheduledJob } from "@/services/api/internalJobs";
import { relativeTime } from "../../utils";
import { formatInterval } from "../utils";

/**
 * Periodic system loops registered with the runtime (reaper, retention prune,
 * health probe, etc.). Each row carries a "Run now" button when the backend
 * exposes a manual-trigger path for the job. The classic Hangfire pattern:
 * don't make the operator wait for a tick if they need it right now.
 */
export const ScheduledJobsPanel = () => {
  const jobs = useScheduledJobs();
  const runJob = useRunScheduledJob();

  return (
    <section className='space-y-3' data-testid='admin-internal-jobs-scheduled'>
      <header>
        <h3 className='font-semibold text-xs text-muted-foreground uppercase tracking-eyebrow'>
          Scheduled jobs
        </h3>
      </header>

      <AdminAsync
        query={jobs}
        noun='scheduled jobs'
        skeleton={<Skeleton className='h-24 w-full' />}
      >
        {(data) => (
          <div className='divide-y divide-border/60 overflow-hidden border border-border/60 bg-card'>
            {data.map((job) => (
              <ScheduledJobRow
                key={job.name}
                job={job}
                running={runJob.isPending && runJob.variables?.name === job.name}
                onRun={(triggerPath) => runJob.mutate({ name: job.name, triggerPath })}
              />
            ))}
          </div>
        )}
      </AdminAsync>
    </section>
  );
};

const ScheduledJobRow = ({
  job,
  running,
  onRun
}: {
  job: ScheduledJob;
  running: boolean;
  onRun: (triggerPath: string) => void;
}) => {
  const triggerPath = job.trigger_path;
  return (
    <div
      className='flex flex-col gap-3 p-3 sm:flex-row sm:items-center sm:justify-between'
      data-testid={`admin-internal-jobs-scheduled-row-${job.name}`}
    >
      <div className='flex min-w-0 flex-col gap-1'>
        <div className='flex items-center gap-2'>
          <span className='font-mono text-xs'>{job.name}</span>
          <span className='inline-flex items-center gap-1 rounded-full bg-muted/60 px-1.5 py-0.5 font-medium text-3xs text-muted-foreground tabular-nums'>
            <ClockIcon className='size-2.5' />
            every {formatInterval(job.interval_secs)}
          </span>
        </div>
        <p className='text-muted-foreground text-xs'>{job.description}</p>
        <LastRun job={job} />
      </div>
      {triggerPath ? (
        <Button
          size='sm'
          variant='outline'
          disabled={running}
          onClick={() => onRun(triggerPath)}
          className='shrink-0 gap-1.5'
        >
          {running ? (
            <CircleNotchIcon className='size-3.5 animate-spin' />
          ) : (
            <PlayIcon className='size-3.5' />
          )}
          Run now
        </Button>
      ) : null}
    </div>
  );
};

/**
 * `null` is "not measured", not "never ran": the server registers these loops statically
 * and records no run, so a dash here read as a loop that had stopped (the third outcome).
 */
const LastRun = ({ job }: { job: ScheduledJob }) =>
  job.last_known_run_at ? (
    <p
      className='text-2xs text-muted-foreground tabular-nums'
      data-testid={`admin-internal-jobs-scheduled-last-run-${job.name}`}
    >
      Last run: {relativeTime(job.last_known_run_at)}
    </p>
  ) : (
    <p
      className='text-2xs text-muted-foreground'
      data-testid={`admin-internal-jobs-scheduled-last-run-${job.name}`}
      title="The server does not record this loop's runs, so whether it ran is not known here."
    >
      Last run: not recorded
    </p>
  );
