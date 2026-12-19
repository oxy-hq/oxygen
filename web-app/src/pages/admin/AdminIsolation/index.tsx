import { ArrowsClockwiseIcon, CubeIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Card, CardContent, CardHeader } from "@/components/ui/shadcn/card";
import { useIsolationRuns, useIsolationSummary } from "@/hooks/api/adminIsolation";
import type { IsolationKind } from "@/services/api/adminIsolation";
import { AdminAsync } from "../components/AdminAsync";
import { AdminEmptyState } from "../components/AdminEmptyState";
import { AdminKpiStrip } from "../components/AdminKpiStrip";
import { AdminLoadMore } from "../components/AdminLoadMore";
import { AdminPage } from "../components/AdminPage";
import { useAdminListParams } from "../components/useAdminListParams";
import { countOf } from "../utils";
import { ISOLATION_FILTER_KEYS, IsolationFilters } from "./components/IsolationFilters";
import { IsolationRunsTable } from "./components/IsolationRunsTable";
import { summaryKpis } from "./isolationModel";

const WINDOW_DAYS = 7;

/**
 * `/admin/isolation` — the runs that executed in an isolated sandbox (the Claude CLI
 * task, the isolation probe) and what each sandbox reported.
 */
export default function AdminIsolation() {
  const [filters, setFilter] = useAdminListParams(ISOLATION_FILTER_KEYS);
  const summary = useIsolationSummary(WINDOW_DAYS);
  const runs = useIsolationRuns({
    kind: filters.kind as IsolationKind | undefined,
    status: filters.status
  });
  const refreshing = runs.isFetching || summary.isFetching;

  return (
    <AdminPage
      width='wide'
      description='Runs in isolated sandboxes, and what each sandbox reported.'
      info={
        <>
          Claude CLI and probe runs, from their run rows. Sandbox, exit and acquire come from each
          run's report, failed runs included; a run that never got a sandbox has none. Model calls
          are the proxy's own tally. Acquire is how long a run waited for its sandbox; a warm pool
          answers in about 100 ms. A Claude CLI run that finds no sandbox waits and retries for up
          to 10 minutes; a probe that finds none fails. Warm-pool readiness lives in Kubernetes: the{" "}
          <code>OxySandboxWarmPoolEmpty</code> alert watches it.
        </>
      }
      data-testid='admin-isolation'
    >
      <div className='flex flex-col gap-4'>
        <AdminAsync query={summary} noun='the summary' rows={1}>
          {(data) => <AdminKpiStrip items={summaryKpis(data)} data-testid='admin-isolation-kpis' />}
        </AdminAsync>
        <Card>
          <CardHeader className='flex-row flex-wrap items-center justify-between gap-2 space-y-0 border-b py-3'>
            <IsolationFilters filters={filters} setFilter={setFilter} />
            <div className='flex items-center gap-3'>
              {runs.data ? (
                <span className='text-muted-foreground text-xs' data-testid='admin-isolation-count'>
                  {countOf(runs.total ?? runs.items.length, "run")}
                  {runs.hasNextPage && runs.total === null ? "+" : ""}
                </span>
              ) : null}
              <Button
                variant='outline'
                size='sm'
                onClick={() => {
                  void runs.refetch();
                  void summary.refetch();
                }}
                disabled={refreshing}
                data-testid='admin-isolation-refresh'
              >
                <ArrowsClockwiseIcon className={`size-4 ${refreshing ? "animate-spin" : ""}`} />
                Refresh
              </Button>
            </div>
          </CardHeader>
          <CardContent className='p-0'>
            <AdminAsync
              query={runs}
              noun='runs'
              rows={6}
              className='p-4'
              isEmpty={() => runs.items.length === 0}
              empty={
                <AdminEmptyState
                  icon={CubeIcon}
                  title={
                    filters.kind || filters.status
                      ? "No runs match these filters."
                      : "No isolated runs yet."
                  }
                  data-testid='admin-isolation-empty'
                />
              }
            >
              {() => (
                <>
                  <IsolationRunsTable runs={runs.items} />
                  <AdminLoadMore list={runs} noun='run' />
                </>
              )}
            </AdminAsync>
          </CardContent>
        </Card>
      </div>
    </AdminPage>
  );
}
