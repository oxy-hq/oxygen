import { useMemo } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useFailureGroups, useRecentFailures } from "@/hooks/api/internalJobs";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { FailureGroup } from "@/services/api/internalJobs";
import { PathBar } from "../../../AdminCustomApps/components/AppBrowser/PathBar";
import { useRailFocus } from "../../../AdminCustomApps/components/AppBrowser/useRailFocus";
import { causesFrom, causesPath, causesSummary, jobsForCause } from "../../failureCauses";
import { useLive } from "../../LiveContext";
import { useFailureSelection } from "../../useFailureSelection";
import { CauseJobsColumn } from "./components/CauseJobsColumn";
import { CausesColumn } from "./components/CausesColumn";
import { FailingKpis } from "./components/FailingKpis";
import { FailureDetailPane } from "./components/FailureDetailPane";

/** The window the causes cover. A week: a nightly failure reads as recurring. */
const DAYS = 7;
/** The recent failures the jobs console holds, and so the jobs a cause can show. */
const RECENT = 200;

/**
 * "What broke and why", as a column browser: causes, then the jobs one cause took down,
 * then the job's debug panel. It replaces the failing-groups list, which was a row per
 * cause *per workspace* (seven rows of `27 of 30 rollups failed` on dev, one fault) and
 * whose "Show jobs" filled the console's search with a workspace name — so it showed
 * that workspace's other failures too, and scrolled away from the cause to do it.
 *
 * **Only this part of the page converts.** The health ribbon is a live reading, the jobs
 * console below is where dead jobs are retried and deleted in batches, and the worker
 * fleet and schedules are status panels; none of those is a hierarchy to walk. So the
 * browser is a fixed-height region inside the page, not the page.
 *
 * **The tiers show once a cause is picked.** With none, the pane lists every cause at the
 * browser's width (`CausesList`), two lines each; the Causes column is for moving between
 * causes once you are reading one. Below `lg` the columns are hidden, as in every browser
 * here, and the pane lists a cause's jobs itself (`RailFallbackList`).
 */
export function FailureBrowser() {
  const { paused } = useLive();
  const groups = useFailureGroups(DAYS, { paused });
  return (
    <section className='space-y-2' data-testid='admin-internal-jobs-failing'>
      <h3 className='font-semibold text-md'>Failing now</h3>
      <AdminAsync
        query={groups}
        noun='failure groups'
        skeleton={<Skeleton className='h-128 w-full' />}
      >
        {(data) => <FailureBrowserBody groups={data.groups} days={data.days} />}
      </AdminAsync>
    </section>
  );
}

function FailureBrowserBody({ groups, days }: { groups: FailureGroup[]; days: number }) {
  const { paused } = useLive();
  const recent = useRecentFailures(RECENT, { paused });
  const selection = useFailureSelection();
  const causes = useMemo(() => causesFrom(groups), [groups]);
  const summary = useMemo(() => causesSummary(causes), [causes]);
  const cause = causes.find((c) => c.id === selection.cause) ?? null;
  // Only once the recent failures have answered: until then no job is selected, and the
  // column and pane gate on `recent` themselves rather than reading `data ?? []`.
  const job = useMemo(
    () =>
      cause && recent.data
        ? (jobsForCause(recent.data, cause).find((j) => j.task_id === selection.job) ?? null)
        : null,
    [cause, recent.data, selection.job]
  );

  const depths = useMemo(() => (cause ? [0, 1] : [0]), [cause]);
  const { railRef, moveFocus } = useRailFocus(depths);

  return (
    <>
      {/* The window's numbers above the browser, not inside its pane: they read the
          same whatever is selected, and the pane is the width the causes need. */}
      <FailingKpis summary={summary} days={days} />
      <div
        className='flex h-128 flex-col border border-border/60 bg-card'
        data-testid='admin-internal-jobs-browser'
      >
        <div className='flex min-h-0 flex-1'>
          {/* The tiers appear once a cause is picked. Before that the pane lists every
              cause at the browser's full width: a 320px column of one truncated mono
              line each could not tell one cause from the next. */}
          {cause ? (
            <div
              ref={railRef}
              className='flex min-h-0 min-w-0 shrink-0 overflow-x-auto max-lg:hidden'
              data-testid='admin-internal-jobs-browser-rail'
            >
              <CausesColumn
                causes={causes}
                summary={summary}
                selection={selection}
                onLeaveColumn={(delta) => moveFocus(0, delta)}
              />
              <CauseJobsColumn
                recent={recent}
                cause={cause}
                selection={selection}
                onLeaveColumn={(delta) => moveFocus(1, delta)}
              />
            </div>
          ) : null}
          <div
            className='min-h-0 min-w-0 flex-1 overflow-y-auto p-4'
            data-testid='admin-internal-jobs-pane'
          >
            <FailureDetailPane
              summary={summary}
              days={days}
              causes={causes}
              cause={cause}
              recent={recent}
              job={job}
              recentLimit={RECENT}
              selection={selection}
            />
          </div>
        </div>
        <div className='flex shrink-0 items-center border-t'>
          <PathBar
            segments={causesPath(selection.pathname, selection.params, cause, job)}
            testId='admin-internal-jobs-browser-path'
          />
        </div>
      </div>
    </>
  );
}
