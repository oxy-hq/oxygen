import { useDecisionSearch } from "@/hooks/api/useDecisions";
import type { DecisionCandidate, DecisionRunView } from "@/types/decision";
import RoundTable from "./RoundTable";
import SearchGraphSection from "./SearchGraphSection";

/** Why there is no trace to show yet, in words; `null` when one can be asked for. */
function notYet(run: DecisionRunView["run"]): string | null {
  if (run.status === "done" || run.status === "partial") return null;
  if (run.status === "queued" || run.status === "running")
    return "The rounds appear here once the run finishes.";
  return "This run stored no results, so its search cannot be replayed.";
}

/** The panel's body: why there is nothing yet, the error, or the graph and the rounds. */
function SearchBody({
  run,
  best,
  waiting,
  search
}: {
  run: DecisionRunView["run"];
  best: DecisionCandidate | null;
  waiting: string | null;
  search: ReturnType<typeof useDecisionSearch>;
}) {
  if (waiting !== null) return <p className='text-muted-foreground text-sm'>{waiting}</p>;
  if (search.isError) return <p className='text-destructive text-sm'>{search.error.message}</p>;
  if (search.isPending) return <p className='text-muted-foreground text-sm'>Loading…</p>;
  const { data } = search;
  const trace = data.trace;
  if (!trace) {
    return (
      <p className='text-muted-foreground text-sm' data-testid='decision-search-withheld'>
        {data.reach ? `${data.reach.charAt(0).toUpperCase()}${data.reach.slice(1)}.` : null}
      </p>
    );
  }
  const checked = best?.vs_baseline?.[0]?.n_pairs;
  return (
    <>
      <SearchGraphSection
        runId={run.run_id}
        trace={trace}
        checked={trace.finished ? checked : undefined}
        pickOrdinal={best?.ordinal ?? null}
      />
      <div className='flex flex-col gap-2'>
        {trace.rounds.map((r, i) => (
          <RoundTable
            key={r.scenarios}
            runId={run.run_id}
            round={r}
            index={i}
            last={i === trace.rounds.length - 1}
          />
        ))}
      </div>
    </>
  );
}

/**
 * How an optimize reached its pick: each round of the search, who it ranked on how many
 * scenarios, and who went on; then the check of the top against live on fresh scenarios.
 */
export default function SearchPanel({
  run,
  best
}: {
  run: DecisionRunView["run"];
  best: DecisionCandidate | null;
}) {
  const waiting = notYet(run);
  const search = useDecisionSearch(run.run_id, waiting === null);
  const trace = search.data?.trace;
  return (
    <section
      aria-label='How the search got here'
      className='rounded-md border'
      data-testid='decision-search'
    >
      <div className='flex flex-wrap items-baseline justify-between gap-2 border-b px-3 py-2.5'>
        <h2 className='font-semibold text-sm'>How the search got here</h2>
        {trace && (
          <p className='text-muted-foreground text-xs'>
            {trace.method === "grid"
              ? "Every candidate on every scenario, in one round."
              : "Each round ranks the survivors on more scenarios and keeps the better half, plus live."}
          </p>
        )}
      </div>
      <div className='p-3'>
        <SearchBody run={run} best={best} waiting={waiting} search={search} />
      </div>
    </section>
  );
}
