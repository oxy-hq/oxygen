import { CheckCircleIcon, WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { QueueRow } from "@/services/api/internalJobs";
import type { CausesSummary, FailureCause } from "../../../failureCauses";
import type { FailureSelection } from "../../../useFailureSelection";
import { CauseDetail } from "./CauseDetail";
import { CausesList } from "./CausesList";
import { JobDetail } from "./JobDetail";

/**
 * The pane: every cause, two lines each, with nothing selected (at every width: it is
 * the wide list the tiers drill into), a cause's full error and reach, or one job's debug
 * panel. A stale `?cause=` (it stopped
 * failing, or the link is from another deployment) says so; it never redirects.
 */
export const FailureDetailPane = ({
  summary,
  days,
  causes,
  cause,
  recent,
  job,
  recentLimit,
  selection
}: {
  summary: CausesSummary;
  days: number;
  causes: readonly FailureCause[];
  cause: FailureCause | null;
  /** The recent failures a cause's jobs are drawn from: the query, so a failed or pending
   *  read is not mistaken for a cause with no jobs. */
  recent: AdminAsyncQuery<QueueRow[]>;
  job: QueueRow | null;
  recentLimit: number;
  selection: FailureSelection;
}) => {
  if (job) return <JobDetail job={job} />;
  if (cause) {
    return (
      <CauseDetail
        cause={cause}
        recent={recent}
        recentLimit={recentLimit}
        jobHref={(id) => selection.hrefFor({ cause: cause.id, job: id })}
      />
    );
  }
  if (selection.cause) {
    return (
      <AdminEmptyState
        icon={WarningIcon}
        title='No cause with that id in the window.'
        description={`It has not failed in the last ${days} days, or the link is from another deployment.`}
        data-testid='admin-internal-jobs-missing-cause'
      />
    );
  }
  if (summary.causes === 0) {
    return (
      <p className='flex items-center gap-2 text-muted-foreground text-xs'>
        <CheckCircleIcon className={cn("size-3.5", ADMIN_TONE.ok.text)} aria-hidden />
        No job has failed or died in the last {days} days.
      </p>
    );
  }
  return <CausesList causes={causes} selection={selection} />;
};
