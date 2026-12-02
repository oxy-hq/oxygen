import { useParams } from "react-router-dom";
import ErrorAlert from "@/components/ui/ErrorAlert";
import { useDecisionRun } from "@/hooks/api/useDecisions";
import { ErrorState, LoadingState } from "@/pages/ide/coordinator/components/PageState";
import type { DecisionRunView } from "@/types/decision";
import { baselineOf, bestOf } from "./candidates";
import CandidatesTable from "./components/CandidatesTable";
import DetailPanel from "./components/DetailPanel";
import InputsPanel from "./components/InputsPanel";
import LiveTestsPanel from "./components/LiveTestsPanel";
import RunFacts from "./components/RunFacts";
import RunHeader from "./components/RunHeader";
import SearchPanel from "./components/SearchPanel";
import SensitivityPanel from "./components/SensitivityPanel";
import SuggestionCard from "./components/SuggestionCard";
import TestLiveButton from "./components/TestLiveButton";

function Shell({ children }: { children: React.ReactNode }) {
  return (
    <div className='flex h-full w-full min-w-0 flex-1 flex-col' data-testid='decision-run-page'>
      {children}
    </div>
  );
}

/** Why the run stopped, and whose entities it reached. */
function RunNotices({ run, reach }: { run: DecisionRunView["run"]; reach?: string | null }) {
  return (
    <>
      {run.status === "failed" && run.error && (
        <ErrorAlert title='The run failed' message={run.error} />
      )}
      {run.status === "partial" && run.partial_reason && (
        <div className='rounded-md border border-warning/50 bg-warning/10 p-3 text-sm'>
          <strong>Stopped short:</strong> {run.partial_reason}. Results rank only the candidates
          that finished.
        </div>
      )}
      {reach && (
        <div className='rounded-md border bg-muted/50 p-3 text-sm' data-testid='decision-run-reach'>
          {reach.charAt(0).toUpperCase() + reach.slice(1)}.
        </div>
      )}
    </>
  );
}

/** One run: its lifecycle, its suggestion, every candidate, and what it rests on. */
export default function DecisionRunPage() {
  const { runId = "" } = useParams();
  const { data, isPending, error, refetch } = useDecisionRun(runId);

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

  const { run, candidates, sensitivity, reach } = data;
  const baseline = baselineOf(candidates);
  const best = run.mode === "optimize" ? bestOf(candidates) : null;
  return (
    <Shell>
      <RunHeader run={run} />
      <div className='flex flex-1 flex-col gap-4 overflow-y-auto p-4 *:shrink-0'>
        <RunNotices run={run} reach={reach} />
        <RunFacts view={data} />
        {baseline && best && (
          <SuggestionCard
            baseline={baseline}
            best={best}
            action={<TestLiveButton run={run} baseline={baseline} best={best} />}
          />
        )}
        <LiveTestsPanel decision={run.decision} />
        {candidates.length > 0 && <CandidatesTable runId={run.run_id} candidates={candidates} />}
        {run.mode === "optimize" && <SearchPanel run={run} best={best} />}
        <div className='grid gap-4 lg:grid-cols-2'>
          {sensitivity?.parameters && <SensitivityPanel sensitivity={sensitivity} />}
          <InputsPanel run={run} />
        </div>
        <DetailPanel run={run} />
      </div>
    </Shell>
  );
}
