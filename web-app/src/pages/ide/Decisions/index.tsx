import { ScalesIcon } from "@phosphor-icons/react";
import ErrorAlert from "@/components/ui/ErrorAlert";
import { Button } from "@/components/ui/shadcn/button";
import { useDecisionRuns } from "@/hooks/api/useDecisions";
import { EmptyState, ErrorState, LoadingState } from "@/pages/ide/coordinator/components/PageState";
import DecisionFilter from "./components/DecisionFilter";
import RunsTable from "./components/RunsTable";
import StatusFilter from "./components/StatusFilter";
import SummaryTiles from "./components/SummaryTiles";
import { PAGE_SIZE, useRunsFilter } from "./useRunsFilter";

function Shell({ children }: { children: React.ReactNode }) {
  return (
    <div className='flex h-full w-full min-w-0 flex-1 flex-col' data-testid='decisions-page'>
      {children}
    </div>
  );
}

function RefreshError({ message, retry }: { message: string; retry: () => void }) {
  return (
    <div className='px-4 pt-2'>
      <ErrorAlert
        title='Could not refresh runs'
        message={message}
        actions={
          <Button variant='outline' size='sm' onClick={retry}>
            Retry
          </Button>
        }
      />
    </div>
  );
}

function Pager(props: { pages: number; page: number; setPage: (p: number) => void }) {
  const { pages, page, setPage } = props;
  if (pages <= 1) return null;
  return (
    <div className='flex items-center justify-end gap-2 border-t px-3 py-2 text-muted-foreground text-xs'>
      Page {page + 1} of {pages}
      <Button size='sm' variant='outline' disabled={page === 0} onClick={() => setPage(page - 1)}>
        Previous
      </Button>
      <Button
        size='sm'
        variant='outline'
        disabled={page + 1 >= pages}
        onClick={() => setPage(page + 1)}
      >
        Next
      </Button>
    </div>
  );
}

/**
 * Every decision run in the workspace the viewer may see: evaluate, optimize
 * and backtest. A run only suggests parameters; it never changes a live value.
 * A failed read is an error with a retry, never an empty list.
 */
export default function DecisionsPage() {
  const f = useRunsFilter();
  const { data, isPending, error, refetch } = useDecisionRuns(f.filter);

  if (isPending)
    return (
      <Shell>
        <LoadingState />
      </Shell>
    );
  if (error && !data)
    return (
      <Shell>
        <ErrorState message={error.message} onRetry={() => refetch()} />
      </Shell>
    );

  const names = Array.from(
    new Set([...(data.decisions ?? []).map((d) => d.name), ...data.runs.map((r) => r.decision)])
  ).sort();
  const pages = Math.max(1, Math.ceil(data.total / PAGE_SIZE));
  const filtered = Boolean(f.status || f.decision);

  return (
    <Shell>
      {error && <RefreshError message={error.message} retry={() => refetch()} />}
      <div className='border-border border-b px-4 py-2.5'>
        <h1 className='font-semibold text-base leading-tight'>Decisions</h1>
        <p className='text-muted-foreground text-xs'>
          Every evaluate, optimize and backtest run. A run only suggests parameters; it never
          changes a live value.
        </p>
      </div>
      <div className='flex flex-1 flex-col gap-4 overflow-y-auto p-4 *:shrink-0'>
        <SummaryTiles list={data} />
        <div className='rounded-md border'>
          <div className='flex flex-wrap items-center justify-between gap-3 border-b px-3 py-2.5'>
            <StatusFilter value={f.status} counts={data.counts} onChange={f.setStatus} />
            <DecisionFilter names={names} value={f.decision} onChange={f.setDecision} />
          </div>
          {data.runs.length === 0 ? (
            <EmptyState
              className='py-16'
              icon={ScalesIcon}
              title={filtered ? "No runs match these filters" : "No decision runs yet"}
              hint={
                filtered
                  ? undefined
                  : "Runs appear here when an app starts one through ctx.math or the decision run API."
              }
            />
          ) : (
            <div className='overflow-x-auto'>
              <RunsTable runs={data.runs} />
            </div>
          )}
          <Pager pages={pages} page={f.page} setPage={f.setPage} />
        </div>
      </div>
    </Shell>
  );
}
