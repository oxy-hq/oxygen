import { useQueryClient } from "@tanstack/react-query";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useLatency, useQueueStats } from "@/hooks/api/internalJobs";
import queryKeys from "@/hooks/api/queryKey";
import { AdminAsync } from "../components/AdminAsync";
import { AdminPage } from "../components/AdminPage";
import { FailureBrowser } from "./components/FailureBrowser";
import { HealthRibbon } from "./components/HealthRibbon";
import { JobsConsole } from "./components/JobsConsole";
import { KindLatencyPanel } from "./components/KindLatencyPanel";
import { LiveIndicator } from "./components/LiveIndicator";
import { QueueLanes } from "./components/QueueLanes";
import { QueuePauses } from "./components/QueuePauses";
import { ScheduledJobsPanel } from "./components/ScheduledJobsPanel";
import { WorkerFleetPanel } from "./components/WorkerFleet";
import { LiveProvider, useLive } from "./LiveContext";
import { useInternalJobsHistory } from "./useInternalJobsHistory";

/**
 * Internal Jobs operator console: Oxy-staff cockpit for the task queue and worker fleet.
 * NOT the customer-facing Orchestrator UI.
 *
 * Top to bottom: a health ribbon (counts, oldest waiting, wait p95, throughput); the queue
 * pauses (hold new runs, lift the hold; hidden from a bounded grant); the lanes (per-lane
 * in-flight limits, same gate); "Failing now", the
 * failures by cause; the tasks console, every task in the queue filtered and paged on the
 * server, each row expanding into its history, with Stop for live tasks; work by kind,
 * where tasks wait and where they are slow; then the worker fleet (from the worker
 * registry) beside the scheduled loops. Each region sits behind its own gate and polls its
 * own endpoint, so one being down does not blank the others.
 */
export default function AdminInternalJobsPage() {
  return (
    <LiveProvider>
      <PageBody />
    </LiveProvider>
  );
}

function PageBody() {
  const { paused, togglePaused } = useLive();
  const qc = useQueryClient();
  const queueStats = useQueueStats({ paused });
  const latency = useLatency(24, { paused });
  const history = useInternalJobsHistory(queueStats.data, queueStats.dataUpdatedAt);

  const onRefresh = () => {
    qc.invalidateQueries({ queryKey: queryKeys.internalJobs.all });
  };

  return (
    <AdminPage
      width='wide'
      actions={
        <LiveIndicator
          updatedAt={queueStats.dataUpdatedAt || undefined}
          paused={paused}
          onTogglePaused={togglePaused}
          onRefresh={onRefresh}
          isFetching={queueStats.isFetching}
        />
      }
      data-testid='admin-internal-jobs'
    >
      {/* Independent regions, each behind its own gate: the ribbon, the pauses, the failure
          groups, the console, work by kind, the fleet and the schedule each poll their own
          endpoint, so one being down must not blank the others. The ribbon's two latency
          cells read dashes while theirs has not answered. */}
      <AdminAsync
        query={queueStats}
        noun='queue stats'
        skeleton={<Skeleton className='h-16 w-full' />}
      >
        {(stats) => <HealthRibbon stats={stats} history={history} latency={latency.data ?? null} />}
      </AdminAsync>

      <QueuePauses />

      <QueueLanes />

      {/* What is broken, by cause, before the job-by-job list: the question this page
          is opened with is "what broke and why". A column browser — cause, its jobs, the
          job — because that one question is a hierarchy; the rest of the page is not. */}
      <FailureBrowser />

      <JobsConsole />

      <KindLatencyPanel />

      <div className='grid gap-5 lg:grid-cols-2'>
        <WorkerFleetPanel />
        <ScheduledJobsPanel />
      </div>
    </AdminPage>
  );
}
