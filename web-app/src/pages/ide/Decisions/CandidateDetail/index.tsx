import { ArrowLeftIcon } from "@phosphor-icons/react";
import { Link, useParams } from "react-router-dom";
import { useDecisionRun, useDecisionSearch } from "@/hooks/api/useDecisions";
import { ErrorState, LoadingState } from "@/pages/ide/coordinator/components/PageState";
import RunStatusBadge from "../components/RunStatusBadge";
import { changedParameters, describeChanges, isLive } from "../format";
import { baselineOf, roleLabel } from "../RunDetail/candidates";
import { useDecisionRoutes } from "../useDecisionRoutes";
import JourneyCard from "./components/JourneyCard";
import MetricsCard from "./components/MetricsCard";
import ParametersCard from "./components/ParametersCard";
import StepsCard from "./components/StepsCard";

function Shell({ children }: { children: React.ReactNode }) {
  return (
    <div
      className='flex h-full w-full min-w-0 flex-1 flex-col'
      data-testid='decision-candidate-page'
    >
      {children}
    </div>
  );
}

/** One stored candidate of a run: what it set, how it scored, and how it got there. */
export default function DecisionCandidatePage() {
  const { runId = "", ordinal: raw = "" } = useParams();
  const ordinal = Number(raw);
  const routes = useDecisionRoutes();
  const { data, isPending, error, refetch } = useDecisionRun(runId);
  const optimize = data?.run.mode === "optimize";
  const search = useDecisionSearch(
    runId,
    optimize && data !== undefined && !isLive(data.run.status)
  );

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

  const { run, candidates } = data;
  const candidate = candidates.find((c) => c.ordinal === ordinal) ?? null;
  const live = baselineOf(candidates);
  return (
    <Shell>
      <div className='border-border border-b px-4 py-2.5'>
        <Link
          to={routes.RUN(run.run_id)}
          className='inline-flex items-center gap-1 text-muted-foreground text-xs hover:text-foreground'
        >
          <ArrowLeftIcon aria-hidden className='size-3' /> {run.decision} run
        </Link>
        <div className='mt-1 flex flex-wrap items-center gap-2'>
          <h1 className='font-semibold text-base' data-testid='decision-candidate-title'>
            Candidate {raw} · {candidate ? roleLabel(candidate.role) : "not found"}
          </h1>
          <RunStatusBadge status={run.status} />
        </div>
        {candidate && live && (
          <p className='text-muted-foreground text-xs'>
            {describeChanges(changedParameters(live.parameters, candidate.parameters))}
          </p>
        )}
      </div>
      <div className='flex flex-1 flex-col gap-4 overflow-y-auto p-4 *:shrink-0'>
        {candidate === null ? (
          <p className='text-muted-foreground text-sm'>
            This run stored no candidate {raw}. Only live, the top candidates and infeasible ones
            are kept.
          </p>
        ) : (
          <>
            <div className='grid gap-4 lg:grid-cols-2'>
              <ParametersCard candidate={candidate} live={live} />
              {optimize && (
                <JourneyCard
                  ordinal={ordinal}
                  search={search.data}
                  error={search.error}
                  pending={search.isPending}
                />
              )}
            </div>
            <MetricsCard candidate={candidate} live={live} />
            <StepsCard run={run} ordinal={ordinal} />
          </>
        )}
      </div>
    </Shell>
  );
}
