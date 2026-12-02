import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { AdminAsync, type AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { relativeTime } from "@/pages/admin/utils";
import type { QueueRow } from "@/services/api/internalJobs";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import { type FailureCause, jobsForCause } from "../../../failureCauses";
import type { FailureSelection } from "../../../useFailureSelection";

const WIDTH = "w-56 2xl:w-64";

/**
 * The second tier: this cause's jobs among the recent failures the page holds, newest
 * first. A row is the workspace and when; a dead job (retries exhausted, nothing will try
 * again) says so in danger. Its label is the workspace, so type-ahead jumps to a tenant.
 *
 * **Its own gate, on the recent-failures fetch.** The causes come from one endpoint and
 * the jobs from another. Reading `data ?? []` made a 500 or a fetch still in flight say
 * "None among the latest failures": a server that did not answer, drawn as a cause with no
 * jobs. `AdminAsync` tells the three apart and offers a Retry, as `CompileRevisionsColumn`
 * does for its own fetch.
 */
export const CauseJobsColumn = ({
  recent,
  cause,
  selection,
  onLeaveColumn
}: {
  recent: AdminAsyncQuery<QueueRow[]>;
  cause: FailureCause;
  selection: FailureSelection;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <AdminAsync
    query={recent}
    noun='recent jobs'
    className={`${WIDTH} shrink-0 border-r p-2`}
    skeleton={
      <div className={`${WIDTH} shrink-0 space-y-1 border-r p-2`}>
        <Skeleton className='h-8' />
        <Skeleton className='h-8' />
        <Skeleton className='h-8' />
      </div>
    }
  >
    {(rows) => (
      <ColumnPane
        id='jobs'
        label='Jobs'
        depth={1}
        width={WIDTH}
        testIdPrefix='admin-internal-jobs-browser'
        selectedId={selection.job}
        empty='None among the latest failures.'
        onSelect={selection.selectJob}
        onLeaveColumn={onLeaveColumn}
        rows={jobsForCause(rows, cause).map((job) => ({
          id: job.task_id,
          label: job.workspace_name ?? "No workspace",
          href: selection.hrefFor({ cause: selection.cause, job: job.task_id }),
          children: <JobCell job={job} />
        }))}
      />
    )}
  </AdminAsync>
);

const JobCell = ({ job }: { job: QueueRow }) => (
  <>
    <span className='min-w-0 flex-1 truncate'>{job.workspace_name ?? "No workspace"}</span>
    <span className='shrink-0 text-3xs tabular-nums opacity-60'>
      {relativeTime(job.updated_at)}
    </span>
    {job.queue_status === "dead" ? (
      <AdminToneTag problem={{ label: "dead", tone: "danger" }} title='Retries exhausted' />
    ) : null}
  </>
);
