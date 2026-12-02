import { CheckCircleIcon, WarningIcon } from "@phosphor-icons/react";
import { cn } from "@/libs/shadcn/utils";
import type { AdminAsyncQuery } from "@/pages/admin/components/AdminAsync";
import { AdminEmptyState } from "@/pages/admin/components/AdminEmptyState";
import { AdminKpiStrip } from "@/pages/admin/components/AdminKpiStrip";
import { AdminToneTag } from "@/pages/admin/components/AdminToneTag";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { RailFallbackList } from "@/pages/admin/components/RailFallbackList";
import type { QueueRow } from "@/services/api/internalJobs";
import {
  type CausesSummary,
  causeLabel,
  causesInOrder,
  causeTone,
  type FailureCause
} from "../../../failureCauses";
import type { FailureSelection } from "../../../useFailureSelection";
import { CauseDetail } from "./CauseDetail";
import { JobDetail } from "./JobDetail";

/**
 * The pane to the right of the tiers: the window's numbers with nothing selected, a
 * cause's full error and reach, or one job's debug panel. A stale `?cause=` (it stopped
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
  return <FailuresOverview summary={summary} days={days} causes={causes} selection={selection} />;
};

const FailuresOverview = ({
  summary,
  days,
  causes,
  selection
}: {
  summary: CausesSummary;
  days: number;
  causes: readonly FailureCause[];
  selection: FailureSelection;
}) => (
  <div className='space-y-4'>
    <AdminKpiStrip
      data-testid='admin-internal-jobs-failing-kpis'
      items={[
        { id: "causes", label: "Causes", value: summary.causes, caption: `last ${days} days` },
        { id: "failures", label: "Failures", value: summary.failures.toLocaleString("en-US") },
        { id: "workspaces", label: "Workspaces hit", value: summary.workspaces },
        {
          id: "dead",
          label: "Dead jobs",
          value: summary.dead,
          quiet: summary.dead === 0,
          tone: summary.dead > 0 ? "danger" : undefined,
          caption: "retries exhausted"
        }
      ]}
    />
    {/* Below `lg` the Causes column is hidden; without this the section is four numbers
        and no way to see what failed. */}
    <RailFallbackList
      title='Causes'
      testId='admin-internal-jobs-causes-fallback'
      empty='Nothing has failed in the window.'
      items={causesInOrder(causes).map((c) => ({
        id: c.id,
        href: selection.hrefFor({ cause: c.id, job: null }),
        label: <span className='font-mono text-2xs'>{causeLabel(c)}</span>,
        trailing: (
          <AdminToneTag
            problem={{ label: `${c.occurrences.toLocaleString("en-US")}×`, tone: causeTone(c) }}
          />
        )
      }))}
    />
  </div>
);
