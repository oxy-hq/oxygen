import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { relativeTime } from "@/pages/admin/utils";
import type { QueueRow } from "@/services/api/internalJobs";
import { ColumnPane } from "../../../../AdminCustomApps/components/AppBrowser/ColumnPane";
import type { FailureSelection } from "../../../useFailureSelection";

/**
 * The second tier: this cause's jobs among the recent failures the page holds, newest
 * first. A row is the workspace and when; a dead job (retries exhausted, nothing will try
 * again) says so in danger. Its label is the workspace, so type-ahead jumps to a tenant.
 */
export const CauseJobsColumn = ({
  jobs,
  selection,
  onLeaveColumn
}: {
  jobs: readonly QueueRow[];
  selection: FailureSelection;
  onLeaveColumn: (delta: -1 | 1) => void;
}) => (
  <ColumnPane
    id='jobs'
    label='Jobs'
    depth={1}
    width='w-56 2xl:w-64'
    testIdPrefix='admin-internal-jobs-browser'
    selectedId={selection.job}
    empty='None among the latest failures.'
    onSelect={selection.selectJob}
    onLeaveColumn={onLeaveColumn}
    rows={jobs.map((job) => ({
      id: job.task_id,
      label: job.workspace_name ?? "No workspace",
      href: selection.hrefFor({ cause: selection.cause, job: job.task_id }),
      children: (
        <>
          <span className='min-w-0 flex-1 truncate'>{job.workspace_name ?? "No workspace"}</span>
          <span className='shrink-0 text-3xs tabular-nums opacity-60'>
            {relativeTime(job.updated_at)}
          </span>
          {job.queue_status === "dead" ? (
            <AdminToneTag problem={{ label: "dead", tone: "danger" }} title='Retries exhausted' />
          ) : null}
        </>
      )
    }))}
  />
);
